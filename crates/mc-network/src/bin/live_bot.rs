//! live_bot: 真进服 bot（连 LIVE mc-server.exe，默认 127.0.0.1:25565）。
//!
//! 用法: live_bot <smoke|drag|fall|stone|furnace> [--addr 127.0.0.1:25565] [--name McpBot]
//!   smoke: join → 移动 → 放 1 石头（BlockUpdate+ack+槽位-1）→ 挖掉（变空气）
//!   drag:  快捷合成拖拽（需提前 /api/give 发木板）：拿起 → 划过两格 → 落子均分
//!   fall:  飞高 35 格再落地摔死 → Health 0 → 点重生 → Respawn+区块+满血 → 再移动
//!   stone: 切石机（需投喂切石机+石头）：脚下放机 → 右键开窗2 → 放料 → 选第2配方 → 取货扣1
//!   furnace: 炉子（需投喂炉子+煤+铁矿）：脚下放炉 → 右键开窗3 → 铁矿进0煤进1 → 等烧好 → 取货扣1+经验涨
//!
//! 所有断言失败即 exit 1 并打印 FAIL 行；全过打印 PASS 行。只用公有协议 API，
//! 与 tests/common.rs 同握手流程（动态等 BatchFinished，不假设视距）。
use mc_network::framing;
use mc_protocol::{packets, write_varint};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const LIVE_DEFAULT: &str = "127.0.0.1:25565";
const BOT_DEFAULT: &str = "McpBot";

async fn read_frame(s: &mut TcpStream) -> std::io::Result<(i32, Vec<u8>)> {
    let mut num = 0i32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let mut b = [0u8; 1];
        s.read_exact(&mut b).await?;
        num |= ((b[0] & 0x7F) as i32) << shift;
        if b[0] & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    if num < 0 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "neg len"));
    }
    let mut buf = vec![0u8; num as usize];
    s.read_exact(&mut buf).await?;
    let (id, n) = mc_protocol::read_varint(&buf).expect("packet id");
    Ok((id, buf[n..].to_vec()))
}

async fn read_frame_timeout(s: &mut TcpStream, dur: Duration) -> std::io::Result<(i32, Vec<u8>)> {
    tokio::time::timeout(dur, read_frame(s))
        .await
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "bot read timeout"))?
}

/// 读包并自动回 keepalive 心跳（live 服 15s 无回显踢人）。
/// 超时放 30s：join 后 Health 包要 ~10s 才来（survival ticker），15s 心跳间隔内必须容忍空档。
async fn next_packet(s: &mut TcpStream) -> std::io::Result<(i32, Vec<u8>)> {
    loop {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(30)).await?;
        if id == packets::PLAY_KEEPALIVE_S2C_ID {
            framing::write_packet(s, packets::PLAY_KEEPALIVE_C2S_ID, &payload).await?;
            continue;
        }
        return Ok((id, payload));
    }
}

/// 走完握手/Login/Config/Join，返回（连接，出生点，初始背包，初始血量）。
async fn join(
    addr: &str,
    name: &str,
) -> Result<(TcpStream, (f64, f64, f64), packets::SetContainerContent, packets::SetHealth), Box<dyn std::error::Error>>
{
    let mut s = TcpStream::connect(addr).await?;
    let port: u16 = addr.rsplit(':').next().unwrap_or("25565").parse().unwrap_or(25565);
    // handshake(login)
    let hs = packets::Handshake {
        protocol_version: 777,
        server_address: "localhost".to_string(),
        server_port: port,
        next_state: packets::HandshakeNextState::Login,
    };
    let mut body = Vec::new();
    hs.encode_body(&mut body);
    let mut framed = Vec::new();
    packets::encode_packet(packets::HANDSHAKE_PACKET_ID, &body, &mut framed);
    s.write_all(&framed).await?;
    // login start
    let mut body = Vec::new();
    packets::encode_string(name, &mut body);
    body.extend_from_slice(&[0u8; 16]);
    let mut start = Vec::new();
    packets::encode_packet(packets::LOGIN_START_PACKET_ID, &body, &mut start);
    s.write_all(&start).await?;
    let (id, _) = next_packet(&mut s).await?;
    assert_eq!(id, packets::LOGIN_SUCCESS_PACKET_ID, "want login success");
    let mut ack = Vec::new();
    packets::encode_login_acknowledged_packet(&mut ack);
    s.write_all(&ack).await?;
    let (id, _) = next_packet(&mut s).await?;
    assert_eq!(id, packets::CONFIG_KNOWN_PACKS_S2C_ID, "want known packs");
    let mut kp = Vec::new();
    packets::encode_config_known_packs_c2s_packet(&packets::ConfigKnownPacks::vanilla(), &mut kp);
    s.write_all(&kp).await?;
    // registry data ×N → update tags → finish
    loop {
        let (id, _) = next_packet(&mut s).await?;
        if id == packets::CONFIG_UPDATE_TAGS_S2C_ID {
            break;
        }
        assert_eq!(id, packets::CONFIG_REGISTRY_DATA_S2C_ID, "want registry data");
    }
    let (id, _) = next_packet(&mut s).await?;
    assert_eq!(id, packets::CONFIG_FINISH_S2C_ID, "want config finish");
    let mut fack = Vec::new();
    packets::encode_config_finish_ack_packet(&mut fack);
    s.write_all(&fack).await?;
    // join: 等 LoginPlay + 出生点 PositionSync + Content + Health + BatchFinished
    // （Content/Health 可能在 Batch 之后到，所以等齐才停，不只等 Batch）。
    let t0 = std::time::Instant::now();
    let (mut login, mut spawn, mut content, mut health, mut batch) = (false, None, None, None, false);
    for n in 0..3000 {
        let (id, payload) = next_packet(&mut s).await?;
        match id {
            x if x == packets::PLAY_LOGIN_PLAY_ID => {
                login = true;
                eprintln!("join t={:.1}s got LoginPlay", t0.elapsed().as_secs_f32());
            }
            x if x == packets::PLAY_PLAYER_POSITION_SYNC_ID => {
                let p = packets::PlayerPositionSync::decode_body(&payload).unwrap().0;
                if spawn.is_none() {
                    eprintln!("join t={:.1}s got PositionSync ({:.1},{:.1},{:.1})", t0.elapsed().as_secs_f32(), p.x, p.y, p.z);
                    spawn = Some((p.x, p.y, p.z));
                }
            }
            x if x == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID => {
                // P67：投喂可能在 join 中途到货（Health 晚到 ~13s 时），必须保留最新背包，
                // 否则场景等待的新 Content 永远不来（旧包已把到货吞掉）。
                eprintln!("join t={:.1}s got Content", t0.elapsed().as_secs_f32());
                content = Some(packets::SetContainerContent::decode_body(&payload).unwrap().0);
            }
            x if x == packets::PLAY_SET_HEALTH_S2C_ID => {
                if health.is_none() {
                    let h = packets::SetHealth::decode_body(&payload).unwrap().0;
                    eprintln!("join t={:.1}s got Health {:.1}", t0.elapsed().as_secs_f32(), h.health);
                    health = Some(h);
                }
            }
            x if x == packets::PLAY_CHUNK_BATCH_FINISHED_ID => {
                if !batch {
                    eprintln!("join t={:.1}s got BatchFinished (pkt #{n})", t0.elapsed().as_secs_f32());
                    batch = true;
                }
            }
            _ => {}
        }
        if login && spawn.is_some() && content.is_some() && health.is_some() && batch {
            break;
        }
    }
    if !(login && content.is_some() && health.is_some()) {
        return Err("join incomplete".into());
    }
    Ok((s, spawn.unwrap(), content.unwrap(), health.unwrap()))
}

fn click_frame(container: i32, state: i32, slot: i16, button: u8, ty: u8) -> Vec<u8> {
    let mut b = Vec::new();
    write_varint(container, &mut b);
    write_varint(state, &mut b);
    b.extend_from_slice(&slot.to_be_bytes());
    b.push(button);
    write_varint(ty as i32, &mut b);
    write_varint(0, &mut b);
    b.push(0);
    b
}

async fn send_click(s: &mut TcpStream, container: i32, state: i32, slot: i16, button: u8, ty: u8) {
    let frame = click_frame(container, state, slot, button, ty);
    framing::write_packet(s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame).await.unwrap();
}

async fn read_content(s: &mut TcpStream) -> packets::SetContainerContent {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(100) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            return packets::SetContainerContent::decode_body(&payload).unwrap().0;
        }
    }
    panic!("no content packet");
}

async fn read_until_health(s: &mut TcpStream, want: f32) -> packets::SetHealth {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_HEALTH_S2C_ID {
            let h = packets::SetHealth::decode_body(&payload).unwrap().0;
            if (h.health - want).abs() < 0.01 {
                return h;
            }
        }
    }
    panic!("health {want} never arrived");
}

async fn send_move(s: &mut TcpStream, x: f64, y: f64, z: f64, on_ground: bool) {
    let mut body = Vec::new();
    packets::MovePlayerPos { x, y, z, on_ground, horizontal_collision: false }
        .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_MOVE_POS_C2S_ID, &body).await.unwrap();
}

macro_rules! check {
    ($cond:expr, $($msg:tt)*) => {
        if !$cond {
            println!("FAIL {}", format!($($msg)*));
            std::process::exit(1);
        }
    };
}

/// smoke: 移动 → 清脚（挖掉历史残留）→ 放 1 石头（真落子+扣1）→ 挖掉（变空气）。
/// 目标固定为脚下格（脚下必实、脚部必空，不猜地形）；先清脚保证幂等重跑。
async fn scenario_smoke(s: &mut TcpStream, _name: &str, spawn: (f64, f64, f64), content: &packets::SetContainerContent) {
    let stone = mc_world::drops::ITEM_STONE;
    let held = content.slots.iter().position(|sl| sl.item_id == stone);
    check!(held.is_some(), "new bot must hold stone, slots={:?}", content.slots.iter().filter(|s| s.item_id != 0).collect::<Vec<_>>());
    // P67：背包按稳定名持久化，重跑时石头不是满 64；记放前数，只断言放后=放前-1。
    let held_before = content.slots[held.unwrap()].count;
    println!("- bot holds stone x{held_before}, health ok");
    let (fx, fy, fz) = spawn;
    send_move(s, fx, fy, fz, true).await;
    // 目标：脚下那格顶面（脚下必实、脚部必空，不猜地形）。
    let (gx, gy, gz) = (fx as i32, fy as i32, fz as i32);
    // 先清脚：之前崩掉的 bot 可能在脚下留了石头；挖一次（空气则 noop）。
    let mut body = Vec::new();
    packets::PlayerAction { status: 3, x: gx, y: gy, z: gz, face: 1, sequence: 500 }
        .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body).await.unwrap();
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(8) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
            if bu.x == gx && bu.y == gy && bu.z == gz {
                println!("- clear feet: now id={}", bu.block_id);
                if bu.block_id == 0 {
                    break;
                }
            }
        }
    }
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx, y: fy as i32 - 1, z: gz, face: 1,
        cursor_x: 0.5f32, cursor_y: 1.0f32, cursor_z: 0.5f32,
        inside_block: false, world_border_hit: false, sequence: 501,
    }
    .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body).await.unwrap();
    let mut saw_update = false;
    let mut saw_slot = false;
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(30) {
        if saw_update && saw_slot {
            break;
        }
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let c = packets::SetContainerContent::decode_body(&payload).unwrap().0;
            println!("- got Content win={} state={} carried={:?}", c.window_id, c.state_id, c.carried);
            for (i, sl) in c.slots.iter().enumerate() {
                if sl.item_id != 0 {
                    println!("    slot{i} = item {} x{}", sl.item_id, sl.count);
                }
            }
            continue;
        }
        if id == packets::PLAY_SET_CONTAINER_SLOT_S2C_ID {
            let sl = packets::SetContainerSlot::decode_body(&payload).unwrap().0;
            println!("- got Slot win={} slot={} item={} x{}", sl.window_id, sl.slot, sl.data.item_id, sl.data.count);
            if sl.data.item_id == stone {
                if sl.data.count == held_before - 1 {
                    saw_slot = true;
                    println!("- held consumed {held_before} -> {} (slot {})", sl.data.count, sl.slot);
                } else {
                    println!("- NOTE stone slot sync count={} (want {})", sl.data.count, held_before - 1);
                }
            }
            continue;
        }
        match id {
            x if x == packets::PLAY_BLOCK_UPDATE_S2C_ID => {
                let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
                if bu.x == gx && bu.y == gy && bu.z == gz && bu.block_id != 0 {
                    saw_update = true;
                    println!("- placed block id={} at ({},{},{})", bu.block_id, bu.x, bu.y, bu.z);
                }
            }
            _ => {}
        }
    }
    check!(saw_update, "stone BlockUpdate never arrived (ghost place?)");
    check!(saw_slot, "held slot sync {} never arrived", held_before - 1);
    let mut body = Vec::new();
    // 挖掉自己刚放的脚下格。
    packets::PlayerAction { status: 3, x: gx, y: gy, z: gz, face: 1, sequence: 502 }
        .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body).await.unwrap();
    let mut saw_air = false;
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(30) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
            if bu.x == gx && bu.y == gy && bu.z == gz && bu.block_id == 0 {
                saw_air = true;
                println!("- dug back to air at y={}", bu.y);
                break;
            }
        }
    }
    check!(saw_air, "dug block never became air");
    println!("PASS smoke: move/place-1-consume/dig-air all live");
}

/// drag: 拿起木板 → 划过两空格 → 落子均分（P61 键值真值 0/1/2）。
/// 木板靠外部 /api/give 投喂：最多等 90s（join 后 Health 也要 ~20s，给投喂留窗口）。
async fn scenario_drag(s: &mut TcpStream, name: &str, join_content: &packets::SetContainerContent) {
    let planks = mc_world::drops::ITEM_OAK_PLANKS;
    println!("- [{name}] waiting for >=2 planks via POST /api/give ...");
    let t0 = std::time::Instant::now();
    let (c, from) = loop {
        // 先查 join 带回的最新包（投喂若在 join 中途到货，包里已有）。
        if let Some(from) = join_content.slots.iter().position(|sl| sl.item_id == planks && sl.count >= 2) {
            break (join_content.clone(), from as i16);
        }
        let c = read_content(s).await;
        if let Some(from) = c.slots.iter().position(|sl| sl.item_id == planks && sl.count >= 2) {
            break (c, from as i16);
        }
        if t0.elapsed() > Duration::from_secs(90) {
            println!("- bag now: {:?}", c.slots.iter().filter(|s| s.item_id != 0).collect::<Vec<_>>());
            check!(false, "no planks arrived in 90s (POST /api/give username={name} item=oak_planks count=8)");
        }
        println!("- ... still waiting ({:.0}s)", t0.elapsed().as_secs_f32());
    };
    let empties: Vec<i16> = c.slots.iter().enumerate()
        .filter(|(i, sl)| sl.item_id == 0 && *i != from as usize && (9..=45).contains(i))
        .take(2).map(|(i, _)| i as i16).collect();
    check!(empties.len() == 2, "need 2 empty bag slots (9..=45) for drag");
    let mut st = 1;
    send_click(s, 0, st, from, 0, packets::CLICK_PICKUP).await; st += 1;
    let c = read_content(s).await;
    let total = c.carried.count;
    check!(c.carried.item_id == planks && total >= 2, "pickup failed, carried={:?}", c.carried);
    let qc = packets::CLICK_QUICK_CRAFT;
    send_click(s, 0, st, -999, 0, qc).await; st += 1; // 起拖（静默）
    send_click(s, 0, st, empties[0], 1, qc).await; st += 1; // 加槽（静默）
    send_click(s, 0, st, empties[1], 1, qc).await; st += 1; // 加槽（静默）
    send_click(s, 0, st, -999, 2, qc).await; // 落子才同步
    let c = read_content(s).await;
    let a = &c.slots[empties[0] as usize];
    let b = &c.slots[empties[1] as usize];
    println!("- drag result: slot{}={:?} slot{}={:?} carried={:?}", empties[0], a, empties[1], b, c.carried);
    check!(c.carried.item_id == 0, "cursor must be empty after even split");
    check!(a.item_id == planks && b.item_id == planks, "both slots must get planks");
    check!(a.count + b.count == total, "split must conserve {}", total);
    println!("PASS drag: {total} planks split {}/{} live", a.count, b.count);
}

/// 读到指定窗口的全量包（其它窗口的跳过；心跳自动回）。
async fn read_content_win(s: &mut TcpStream, win: i32, secs: u64) -> packets::SetContainerContent {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let c = packets::SetContainerContent::decode_body(&payload).unwrap().0;
            if c.window_id == win {
                return c;
            }
        }
    }
    panic!("no content packet for window {win}");
}

async fn send_button(s: &mut TcpStream, container: i32, button: i32) {
    let mut b = Vec::new();
    write_varint(container, &mut b);
    write_varint(button, &mut b);
    framing::write_packet(s, packets::PLAY_CONTAINER_BUTTON_CLICK_C2S_ID, &b).await.unwrap();
}

async fn send_held(s: &mut TcpStream, hotbar: u8) {
    let b = (hotbar as u16).to_be_bytes();
    framing::write_packet(s, packets::PLAY_SET_HELD_ITEM_C2S_ID, &b).await.unwrap();
}

/// stone: 投喂切石机+石头 → 脚下放机 → 右键开窗(menu 24) → 光标放料 → 选配方1 → 取货扣1。
/// 断言：输入 N→N-1、光标拿到第2候选产物、结果槽随选择切换。
async fn scenario_stone(
    s: &mut TcpStream,
    name: &str,
    spawn: (f64, f64, f64),
    join_content: &packets::SetContainerContent,
) {
    let stone = mc_world::drops::ITEM_STONE;
    let cutter = mc_world::drops::ITEM_STONECUTTER;
    println!("- [{name}] waiting for stonecutter+stone via POST /api/give ...");
    let t0 = std::time::Instant::now();
    let mut st: i32 = 1;
    let has_both = |c: &packets::SetContainerContent| {
        c.slots.iter().any(|sl| sl.item_id == cutter && sl.count >= 1)
            && c.slots.iter().any(|sl| sl.item_id == stone && sl.count >= 2)
    };
    // 等投喂到货（join 后 Health 也要 ~20s，给投喂留窗口；先查 join 包，免中途到货被吞）。
    let c0 = loop {
        if has_both(join_content) {
            break join_content.clone();
        }
        let c = read_content_win(s, 0, 100).await;
        let has_cutter = c.slots.iter().any(|sl| sl.item_id == cutter && sl.count >= 1);
        let has_stone = c.slots.iter().any(|sl| sl.item_id == stone && sl.count >= 2);
        if has_cutter && has_stone {
            break c;
        }
        if t0.elapsed() > Duration::from_secs(100) {
            println!("- bag now: {:?}", c.slots.iter().filter(|x| x.item_id != 0).collect::<Vec<_>>());
            check!(false, "no stonecutter+stone in 100s (POST /api/give username={name})");
        }
        println!("- ... still waiting ({:.0}s)", t0.elapsed().as_secs_f32());
    };
    let pos_of = |c: &packets::SetContainerContent, id: i32| {
        c.slots.iter().position(|sl| sl.item_id == id).map(|i| i as i16)
    };
    // 1) 把切石机倒腾到快捷栏 36（hotbar 0），选中它。
    let mut c = c0;
    let cp = pos_of(&c, cutter).unwrap();
    if cp != 36 {
        send_click(s, 0, st, cp, 0, packets::CLICK_PICKUP).await; st += 1;
        c = read_content_win(s, 0, 30).await;
        check!(c.carried.item_id == cutter, "pickup cutter failed, carried={:?}", c.carried);
        send_click(s, 0, st, 36, 0, packets::CLICK_PICKUP).await; st += 1;
        c = read_content_win(s, 0, 30).await;
        // 光标若还有东西（原36槽的），放回原位。
        if c.carried.item_id != 0 {
            send_click(s, 0, st, cp, 0, packets::CLICK_PICKUP).await; st += 1;
            c = read_content_win(s, 0, 30).await;
        }
        check!(c.carried.item_id == 0, "cursor must be empty, carried={:?}", c.carried);
    }
    send_held(s, 0).await;
    let (fx, fy, fz) = spawn;
    send_move(s, fx, fy, fz, true).await;
    let (gx, gy, gz) = (fx as i32, fy as i32, fz as i32);
    // 2) 先清脚（幂等），再把切石机放在脚下格。
    for seq in [500, 501] {
        let mut body = Vec::new();
        packets::PlayerAction { status: 3, x: gx, y: gy, z: gz, face: 1, sequence: seq }
            .encode_body(&mut body);
        framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body).await.unwrap();
        let t1 = std::time::Instant::now();
        while t1.elapsed() < Duration::from_secs(8) {
            let (id, payload) = next_packet(s).await.unwrap();
            if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
                let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
                if bu.x == gx && bu.y == gy && bu.z == gz && bu.block_id == 0 {
                    break;
                }
            }
        }
    }
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx, y: fy as i32 - 1, z: gz, face: 1,
        cursor_x: 0.5f32, cursor_y: 1.0f32, cursor_z: 0.5f32,
        inside_block: false, world_border_hit: false, sequence: 502,
    }
    .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body).await.unwrap();
    // 等切石机落子（BlockUpdate 非空）。
    let t1 = std::time::Instant::now();
    loop {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
            if bu.x == gx && bu.y == gy && bu.z == gz && bu.block_id != 0 {
                println!("- placed stonecutter block id={} at ({},{},{})", bu.block_id, bu.x, bu.y, bu.z);
                break;
            }
        }
        check!(t1.elapsed() < Duration::from_secs(30), "stonecutter never placed");
    }
    // 3) 右键切石机开窗。
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx, y: gy, z: gz, face: 1,
        cursor_x: 0.5f32, cursor_y: 0.5f32, cursor_z: 0.5f32,
        inside_block: false, world_border_hit: false, sequence: 503,
    }
    .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body).await.unwrap();
    let t1 = std::time::Instant::now();
    let mut saw_open = false;
    let mut w2 = None;
    while t1.elapsed() < Duration::from_secs(30) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_OPEN_SCREEN_S2C_ID && !saw_open {
            let o = packets::OpenScreen::decode_body(&payload).unwrap().0;
            println!("- open screen win={} menu={} title={}", o.window_id, o.menu_type, o.title);
            check!(o.window_id == 2 && o.menu_type == 24, "want window 2 menu 24, got {} {}", o.window_id, o.menu_type);
            saw_open = true;
        }
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let cc = packets::SetContainerContent::decode_body(&payload).unwrap().0;
            if cc.window_id == 2 {
                w2 = Some(cc);
                break;
            }
        }
    }
    check!(saw_open && w2.is_some(), "stone GUI never opened");
    // 4) 光标拿石头 → 放进输入槽 0。
    c = read_content_win(s, 0, 30).await;
    let sp = pos_of(&c, stone).unwrap();
    send_click(s, 0, st, sp, 0, packets::CLICK_PICKUP).await; st += 1;
    c = read_content_win(s, 0, 30).await;
    check!(c.carried.item_id == stone, "pickup stone failed, carried={:?}", c.carried);
    let input_n = c.carried.count;
    check!(input_n >= 2, "need >=2 stone, got {input_n}");
    send_click(s, 2, st, 0, 0, packets::CLICK_PICKUP).await; st += 1;
    let mut w = read_content_win(s, 2, 30).await;
    println!("- stone in: input={:?} result={:?}", w.slots[0], w.slots[1]);
    check!(w.slots[0].item_id == stone && w.slots[0].count == input_n, "input must hold {input_n} stone");
    check!(w.slots[1].item_id != 0, "result must show first candidate");
    let first_out = w.slots[1].item_id;
    // 5) 选第 2 个配方 → 结果切换。
    send_button(s, 2, 1).await;
    w = read_content_win(s, 2, 30).await;
    println!("- after select#1: result={:?}", w.slots[1]);
    check!(w.slots[1].item_id != 0 && w.slots[1].item_id != first_out, "result must switch to 2nd candidate, got {:?}", w.slots[1]);
    let want = w.slots[1];
    // 6) 取货 → 输入扣 1、光标拿货。
    send_click(s, 2, st, 1, 0, packets::CLICK_PICKUP).await;
    w = read_content_win(s, 2, 30).await;
    println!("- after take: input={:?} result={:?}", w.slots[0], w.slots[1]);
    check!(w.slots[0].item_id == stone && w.slots[0].count == input_n - 1, "input must drop to {}", input_n - 1);
    // 取货产物在光标（2 窗包 carried 里，左键拿整份时进光标）。
    check!(w.carried.item_id == want.item_id && w.carried.count >= want.count,
        "cursor must hold {}x{}, carried={:?}", want.item_id, want.count, w.carried);
    println!("PASS stone: place/open/feed/select/take all live (in {input_n}->{}, out {}x{})",
        input_n - 1, want.item_id, want.count);
}

/// 等炉子结果槽出现 want_count 个产物（跳过 0x13，顺带记 0x69 最大 total 作经验基线）。
async fn wait_furnace_result(
    s: &mut TcpStream,
    ingot: i32,
    want_count: i32,
    what: &str,
    xp_seen: &mut i32,
) -> packets::SetContainerContent {
    let t1 = std::time::Instant::now();
    loop {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let cc = packets::SetContainerContent::decode_body(&payload).unwrap().0;
            if cc.window_id == 3 && cc.slots[2].item_id == ingot && cc.slots[2].count >= want_count {
                return cc;
            }
        }
        if id == packets::PLAY_SET_EXPERIENCE_S2C_ID {
            let e = packets::SetExperience::decode_body(&payload).unwrap().0;
            *xp_seen = (*xp_seen).max(e.total);
        }
        check!(t1.elapsed() < Duration::from_secs(150), "{what} never finished");
    }
}

/// furnace: 投喂炉子+煤+铁矿 → 脚下放炉 → 右键开窗(menu 14) → 铁矿进槽0、煤进槽1 →
/// 等烧好取货（输入-1、光标拿铁锭、0x69 经验涨）→ 再烧好一块 SHIFT 取（背包收、经验再涨）。
async fn scenario_furnace(
    s: &mut TcpStream,
    name: &str,
    spawn: (f64, f64, f64),
    join_content: &packets::SetContainerContent,
) {
    let furnace = mc_world::drops::ITEM_FURNACE;
    let coal = mc_world::drops::ITEM_COAL;
    let raw = mc_world::drops::ITEM_RAW_IRON;
    let ingot = mc_registry::item_id("minecraft:iron_ingot").unwrap() as i32;
    println!("- [{name}] waiting for furnace+coal+raw_iron via POST /api/give ...");
    let has_all = |c: &packets::SetContainerContent| {
        c.slots.iter().any(|sl| sl.item_id == furnace && sl.count >= 1)
            && c.slots.iter().any(|sl| sl.item_id == coal && sl.count >= 2)
            && c.slots.iter().any(|sl| sl.item_id == raw && sl.count >= 4)
    };
    // 等投喂到货（join 后 Health 也要 ~20s，给投喂留窗口；先查 join 包）。
    let mut c0 = if has_all(join_content) { join_content.clone() } else {
        let t0 = std::time::Instant::now();
        loop {
            let c = read_content_win(s, 0, 100).await;
            if has_all(&c) {
                break c;
            }
            check!(t0.elapsed() < Duration::from_secs(100), "no furnace+coal+raw_iron in 100s");
            println!("- ... still waiting ({:.0}s)", t0.elapsed().as_secs_f32());
        }
    };
    let pos_of = |c: &packets::SetContainerContent, id: i32| {
        c.slots.iter().position(|sl| sl.item_id == id).map(|i| i as i16)
    };
    let mut st: i32 = 1;
    // 经验基线：之后见到的 0x69 total 取最大（join 时的包 join() 没收，基线 0 也行；
    // 关键断言是 T2>T1 两连涨，证明取餐发经验）。
    let mut xp_seen: i32 = 0;
    // 1) 炉子倒腾到快捷栏 36，选中。
    let cp = pos_of(&c0, furnace).unwrap();
    if cp != 36 {
        send_click(s, 0, st, cp, 0, packets::CLICK_PICKUP).await; st += 1;
        c0 = read_content_win(s, 0, 30).await;
        check!(c0.carried.item_id == furnace, "pickup furnace failed, carried={:?}", c0.carried);
        send_click(s, 0, st, 36, 0, packets::CLICK_PICKUP).await; st += 1;
        c0 = read_content_win(s, 0, 30).await;
        if c0.carried.item_id != 0 {
            send_click(s, 0, st, cp, 0, packets::CLICK_PICKUP).await; st += 1;
            c0 = read_content_win(s, 0, 30).await;
        }
        check!(c0.carried.item_id == 0, "cursor must be empty, carried={:?}", c0.carried);
    }
    send_held(s, 0).await;
    let (fx, fy, fz) = spawn;
    send_move(s, fx, fy, fz, true).await;
    let (gx, gy, gz) = (fx as i32, fy as i32, fz as i32);
    // 2) 先清脚（幂等），再把炉子放在脚下格。
    for seq in [500, 501] {
        let mut body = Vec::new();
        packets::PlayerAction { status: 3, x: gx, y: gy, z: gz, face: 1, sequence: seq }
            .encode_body(&mut body);
        framing::write_packet(s, packets::PLAY_PLAYER_ACTION_C2S_ID, &body).await.unwrap();
        let t1 = std::time::Instant::now();
        while t1.elapsed() < Duration::from_secs(8) {
            let (id, payload) = next_packet(s).await.unwrap();
            if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
                let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
                if bu.x == gx && bu.y == gy && bu.z == gz && bu.block_id == 0 {
                    break;
                }
            }
        }
    }
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx, y: fy as i32 - 1, z: gz, face: 1,
        cursor_x: 0.5f32, cursor_y: 1.0f32, cursor_z: 0.5f32,
        inside_block: false, world_border_hit: false, sequence: 502,
    }
    .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body).await.unwrap();
    let t1 = std::time::Instant::now();
    loop {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_BLOCK_UPDATE_S2C_ID {
            let bu = packets::BlockUpdate::decode_body(&payload).unwrap().0;
            if bu.x == gx && bu.y == gy && bu.z == gz && bu.block_id != 0 {
                println!("- placed furnace block id={} at ({},{},{})", bu.block_id, bu.x, bu.y, bu.z);
                break;
            }
        }
        check!(t1.elapsed() < Duration::from_secs(30), "furnace never placed");
    }
    // 3) 右键炉子开窗。
    let mut body = Vec::new();
    packets::UseItemOn {
        hand: 0, x: gx, y: gy, z: gz, face: 1,
        cursor_x: 0.5f32, cursor_y: 0.5f32, cursor_z: 0.5f32,
        inside_block: false, world_border_hit: false, sequence: 503,
    }
    .encode_body(&mut body);
    framing::write_packet(s, packets::PLAY_USE_ITEM_ON_C2S_ID, &body).await.unwrap();
    let t1 = std::time::Instant::now();
    let mut saw_open = false;
    let mut w3 = None;
    while t1.elapsed() < Duration::from_secs(30) {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_OPEN_SCREEN_S2C_ID && !saw_open {
            let o = packets::OpenScreen::decode_body(&payload).unwrap().0;
            println!("- open screen win={} menu={} title={}", o.window_id, o.menu_type, o.title);
            check!(o.window_id == 3 && o.menu_type == 14, "want window 3 menu 14, got {} {}", o.window_id, o.menu_type);
            saw_open = true;
        }
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let cc = packets::SetContainerContent::decode_body(&payload).unwrap().0;
            if cc.window_id == 3 {
                w3 = Some(cc);
                break;
            }
        }
        if id == packets::PLAY_SET_EXPERIENCE_S2C_ID {
            let e = packets::SetExperience::decode_body(&payload).unwrap().0;
            xp_seen = xp_seen.max(e.total);
        }
    }
    check!(saw_open && w3.is_some(), "furnace GUI never opened");
    // 4) 铁矿进槽 0、煤进槽 1（光标中转；win0 快照用已跟踪的 c0，click 后自带新快照，不凭空读）。
    let mut c = c0.clone();
    let rp = pos_of(&c, raw).unwrap();
    send_click(s, 0, st, rp, 0, packets::CLICK_PICKUP).await; st += 1;
    c = read_content_win(s, 0, 30).await;
    check!(c.carried.item_id == raw && c.carried.count >= 4, "pickup raw_iron failed, carried={:?}", c.carried);
    send_click(s, 3, st, 0, 0, packets::CLICK_PICKUP).await; st += 1;
    let mut w = read_content_win(s, 3, 30).await;
    check!(w.carried.item_id == 0, "cursor must be empty after feeding, carried={:?}", w.carried);
    check!(w.slots[0].item_id == raw && w.slots[0].count >= 4, "input must hold raw_iron, got {:?}", w.slots[0]);
    let input_n = w.slots[0].count;
    // win3 放料不碰背包，c（pickup 后 win0 快照）里煤位置仍有效。
    let cop = pos_of(&c, coal).unwrap();
    send_click(s, 0, st, cop, 0, packets::CLICK_PICKUP).await; st += 1;
    c = read_content_win(s, 0, 30).await;
    check!(c.carried.item_id == coal, "pickup coal failed, carried={:?}", c.carried);
    send_click(s, 3, st, 1, 0, packets::CLICK_PICKUP).await; st += 1;
    w = read_content_win(s, 3, 30).await;
    check!(w.slots[1].item_id == coal, "fuel must hold coal, got {:?}", w.slots[1]);
    println!("- fueled: input={:?} fuel={:?}", w.slots[0], w.slots[1]);
    // 5) 等两块烧好再取（0.7/块 floor 后首块 0 经验是原版正确行为；攒 2 块=1.4 必发 1）。
    // ticker 到 completion 会下发窗口 3 全量；0x13 进度条包顺带记经验基线。
    let mut w = wait_furnace_result(s, ingot, 1, "first smelt", &mut xp_seen).await;
    println!("- smelted#1: input={:?} result={:?}", w.slots[0], w.slots[2]);
    check!(w.slots[0].count == input_n - 1, "input must drop to {}", input_n - 1);
    w = wait_furnace_result(s, ingot, 2, "second smelt", &mut xp_seen).await;
    println!("- smelted#2: input={:?} result={:?}", w.slots[0], w.slots[2]);
    check!(w.slots[0].count == input_n - 2, "input must drop to {}", input_n - 2);
    // 6) 左键取货 → 光标拿 2 锭 + 0x69 涨（累计 1.4 发 1）。
    send_click(s, 3, st, 2, 0, packets::CLICK_PICKUP).await; st += 1;
    w = read_content_win(s, 3, 30).await;
    check!(w.carried.item_id == ingot && w.carried.count == 2, "cursor must hold 2 ingots, carried={:?}", w.carried);
    check!(w.slots[2].item_id == 0, "result must clear after take");
    let t1 = std::time::Instant::now();
    let t_after_1 = loop {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_EXPERIENCE_S2C_ID {
            let e = packets::SetExperience::decode_body(&payload).unwrap().0;
            if e.total > xp_seen {
                break e.total;
            }
        }
        check!(t1.elapsed() < Duration::from_secs(30), "no xp after first take (want total>{xp_seen})");
    };
    println!("- xp after take1: {xp_seen} -> {t_after_1}");
    // 7) 第三块烧好后 SHIFT 取（进包，光标 2 锭不动），经验再涨（T2>T1 证明取餐发经验）。
    w = wait_furnace_result(s, ingot, 1, "third smelt", &mut xp_seen).await;
    check!(w.slots[0].count == input_n - 3, "input must drop to {}", input_n - 3);
    send_click(s, 3, st, 2, 0, packets::CLICK_QUICK_MOVE).await;
    w = read_content_win(s, 3, 30).await;
    check!(w.slots[2].item_id == 0, "result must clear after quick-move take");
    check!(w.carried.item_id == ingot && w.carried.count == 2, "quick-move must not touch cursor, carried={:?}", w.carried);
    let t1 = std::time::Instant::now();
    let t_after_2 = loop {
        let (id, payload) = next_packet(s).await.unwrap();
        if id == packets::PLAY_SET_EXPERIENCE_S2C_ID {
            let e = packets::SetExperience::decode_body(&payload).unwrap().0;
            if e.total > t_after_1 {
                break e.total;
            }
        }
        check!(t1.elapsed() < Duration::from_secs(30), "no xp after second take (want total>{t_after_1})");
    };
    println!("PASS furnace: place/open/fuel/3x smelt/take/xp {xp_seen}->{t_after_1}->{t_after_2} all live");
}

/// fall: 飞高 35 格 → 落地摔死（Health 0）→ 点重生 → Respawn+区块+满血 → 再移动。
async fn scenario_fall(s: &mut TcpStream, spawn: (f64, f64, f64)) {
    let (fx, fy, fz) = spawn;
    // 原地垂直拉升（同一区块柱，不触发视距重发）。
    let mut y = fy;
    while y < fy + 35.0 {
        y += 2.0;
        send_move(s, fx, y, fz, false).await;
    }
    println!("- lifted to y={y}");
    // 速降 + 落地。
    let mut yy = y;
    while yy > fy + 4.0 {
        yy -= 4.0;
        send_move(s, fx, yy, fz, false).await;
    }
    send_move(s, fx, fy, fz, true).await;
    let dead = read_until_health(s, 0.0).await;
    println!("- dead on landing, health={}", dead.health);
    // 点重生按钮。
    let mut cmd = Vec::new();
    write_varint(packets::CLIENT_COMMAND_RESPAWN, &mut cmd);
    framing::write_packet(s, packets::PLAY_CLIENT_COMMAND_C2S_ID, &cmd).await.unwrap();
    // 等 Respawn(84) + 区块批 + 回出生点 + 满血。
    let (mut saw_respawn, mut saw_batch, mut saw_pos, mut saw_full) = (false, false, false, false);
    let t0 = std::time::Instant::now();
    while t0.elapsed() < Duration::from_secs(60) {
        let (id, payload) = next_packet(s).await.unwrap();
        match id {
            x if x == packets::PLAY_RESPAWN_S2C_ID => saw_respawn = true,
            x if x == packets::PLAY_CHUNK_BATCH_FINISHED_ID => saw_batch = true,
            x if x == packets::PLAY_PLAYER_POSITION_SYNC_ID => {
                let p = packets::PlayerPositionSync::decode_body(&payload).unwrap().0;
                if (p.x - fx).abs() < 1.0 && (p.z - fz).abs() < 1.0 {
                    saw_pos = true;
                }
            }
            x if x == packets::PLAY_SET_HEALTH_S2C_ID => {
                let h = packets::SetHealth::decode_body(&payload).unwrap().0;
                if h.health >= 20.0 {
                    saw_full = true;
                }
            }
            _ => {}
        }
        if saw_respawn && saw_batch && saw_pos && saw_full {
            break;
        }
    }
    check!(saw_respawn, "no Respawn(0x54) after button (stuck on death screen?)");
    check!(saw_batch, "no chunk batch after Respawn (stuck on Loading Terrain?)");
    check!(saw_pos, "no teleport back to spawn");
    check!(saw_full, "no full-health after respawn");
    println!("- respawned: Respawn+chunks+pos+full-health all live");
    // 复活后还能动 = 真活过来了。
    send_move(s, fx + 1.0, fy, fz, true).await;
    println!("PASS fall: death -> button -> respawn -> move all live");
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let scenario = args.get(1).map(|s| s.as_str()).unwrap_or("smoke");
    let mut addr = LIVE_DEFAULT.to_string();
    let mut name = BOT_DEFAULT.to_string();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--addr" => { addr = args[i + 1].clone(); i += 2; }
            "--name" => { name = args[i + 1].clone(); i += 2; }
            _ => i += 1,
        }
    }
    println!("live_bot {scenario} -> {addr} as {name}");
    let (mut s, spawn, content, health) = join(&addr, &name).await?;
    println!("- joined: spawn=({:.1},{:.1},{:.1}) health={}", spawn.0, spawn.1, spawn.2, health.health);
    match scenario {
        "smoke" => scenario_smoke(&mut s, &name, spawn, &content).await,
        "drag" => scenario_drag(&mut s, &name, &content).await,
        "fall" => scenario_fall(&mut s, spawn).await,
        "stone" => scenario_stone(&mut s, &name, spawn, &content).await,
        "furnace" => scenario_furnace(&mut s, &name, spawn, &content).await,
        _ => {
            println!("FAIL unknown scenario {scenario}");
            std::process::exit(1);
        }
    }
    Ok(())
}
