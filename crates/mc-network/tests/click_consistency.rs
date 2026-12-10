//! P60 点击一致性锤子：200 次确定性 PICKUP（左右键混排，背包窗口），
//! 每次点击后全量包的 46 槽 + 光标必须与本地模型逐字节一致。
//! 若服务端曾发旧快照/吞改/复制，这里立刻抓住（总数守恒查不出的错位也能抓）。
//! 用泥土 + 圆石（两者之间及各自都没有可触发配方，排除合成干扰）。
mod common;

use common::*;
use mc_network::{ChunkCache, DropState, NetConfig};
use mc_protocol::{packets, write_varint};
use mc_world::{MutableWorld, PlayerInventory, DEFAULT_SEED};
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

const MAX_STACK: i32 = 64;

fn click_frame(state: i32, slot: i16, button: u8) -> Vec<u8> {
    let mut b = Vec::new();
    write_varint(0, &mut b);
    write_varint(state, &mut b);
    b.extend_from_slice(&slot.to_be_bytes());
    b.push(button);
    write_varint(packets::CLICK_PICKUP as i32, &mut b);
    write_varint(0, &mut b);
    b.push(0);
    b
}

async fn send_click(s: &mut tokio::net::TcpStream, state: i32, slot: i16, button: u8) {
    let frame = click_frame(state, slot, button);
    mc_network::framing::write_packet(s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &frame)
        .await
        .unwrap();
}

async fn read_content(s: &mut tokio::net::TcpStream) -> packets::SetContainerContent {
    for _ in 0..40 {
        let (id, payload) = read_frame_timeout(s, Duration::from_secs(5)).await.unwrap();
        if id == packets::PLAY_SET_CONTAINER_CONTENT_S2C_ID {
            let (c, _) = packets::SetContainerContent::decode_body(&payload).unwrap();
            if c.window_id == 0 {
                return c;
            }
        }
    }
    panic!("no window-0 content");
}

/// 服务端 click_pickup 的纯复刻（左/右键），用于断言。
fn model_pickup(
    slots: &mut [Option<(i32, i32)>; 46],
    cursor: &mut Option<(i32, i32)>,
    slot: usize,
    button: u8,
) {
    if button == 0 {
        match (slots[slot], *cursor) {
            (None, None) => {}
            (Some(s), None) => {
                *cursor = Some(s);
                slots[slot] = None;
            }
            (None, Some(c)) => {
                slots[slot] = Some(c);
                *cursor = None;
            }
            (Some((aid, ac)), Some((bid, bc))) if aid == bid => {
                let room = MAX_STACK - ac;
                if room <= 0 {
                    return;
                }
                let take = room.min(bc);
                slots[slot] = Some((aid, ac + take));
                *cursor = if bc > take {
                    Some((bid, bc - take))
                } else {
                    None
                };
            }
            (a, b) => {
                slots[slot] = b;
                *cursor = a;
            }
        }
    } else {
        match (slots[slot], *cursor) {
            (None, None) => {}
            (None, Some((bid, bc))) => {
                slots[slot] = Some((bid, 1));
                *cursor = if bc > 1 { Some((bid, bc - 1)) } else { None };
            }
            (Some((aid, ac)), None) => {
                let take = (ac + 1) / 2;
                *cursor = Some((aid, take));
                slots[slot] = if ac > take {
                    Some((aid, ac - take))
                } else {
                    None
                };
            }
            (Some((aid, ac)), Some((bid, bc))) if aid == bid && ac < MAX_STACK => {
                slots[slot] = Some((aid, ac + 1));
                *cursor = if bc > 1 { Some((bid, bc - 1)) } else { None };
            }
            _ => {}
        }
    }
}

fn to_slot(s: &Option<(i32, i32)>) -> packets::Slot {
    match s {
        Some((id, c)) => packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: *id,
            count: *c,
            potion: None,
        },
        None => packets::Slot::empty(),
    }
}

#[tokio::test]
async fn window0_pickup_sequence_matches_model_exactly() {
    let dir = std::env::temp_dir().join(format!("mc-p60-hammer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let dirt = mc_world::drops::ITEM_DIRT;
    let cobble = mc_world::drops::ITEM_COBBLESTONE;
    assert_ne!(dirt, cobble);
    let mut inv = PlayerInventory::new();
    inv.set_slot(9, Some((dirt, 64)));
    inv.set_slot(10, Some((cobble, 32)));
    inv.set_slot(11, Some((dirt, 5)));
    let addr = {
        inv.save_to_dir(&dir, "Hammer", DEFAULT_SEED).unwrap();
        let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
        let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
        let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
        let config = NetConfig::new(100, "p60-hammer".into(), Arc::new(AtomicUsize::new(0)))
            .with_view_distance(2)
            .with_chunk_cache(cache)
            .with_mutable_world(Arc::clone(&mutable))
            .with_drops(drops);
        spawn_server(config).await
    };
    let mut s = login_and_join(addr, "Hammer", 2).await;
    let _ = read_content(&mut s).await;

    // 本地模型（与服务端同初态；背包预填过，不会再发新手套件）。
    let mut slots: [Option<(i32, i32)>; 46] = [None; 46];
    slots[9] = Some((dirt, 64));
    slots[10] = Some((cobble, 32));
    slots[11] = Some((dirt, 5));
    let mut cursor: Option<(i32, i32)> = None;

    // 确定性伪随机（xorshift64，固定种子）：槽位 9..=14 × 左右键。
    let mut rng: u64 = 0x12345678_9abcdef1;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for i in 0..300 {
        let slot = 9 + (next() % 6) as i16;
        let button = if next() % 4 == 0 { 1 } else { 0 };
        model_pickup(&mut slots, &mut cursor, slot as usize, button);
        send_click(&mut s, i as i32 + 1, slot, button).await;
        let c = read_content(&mut s).await;
        for (idx, want) in slots.iter().enumerate() {
            assert_eq!(
                c.slots[idx],
                to_slot(want),
                "op {i}: slot {idx} diverged (button {button})"
            );
        }
        assert_eq!(c.carried, to_slot(&cursor), "op {i}: cursor diverged");
        // 全程结果槽必须为空（泥土/圆石无配方，不许凭空合成）。
        assert_eq!(c.slots[0], packets::Slot::empty(), "op {i}: phantom craft");
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// SWAP 数字键：槽↔快捷栏/副手互换，每次全量包逐字节对账。
#[tokio::test]
async fn window0_swap_matches_model_exactly() {
    let dir = std::env::temp_dir().join(format!("mc-p60-hammer2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let dirt = mc_world::drops::ITEM_DIRT;
    let cobble = mc_world::drops::ITEM_COBBLESTONE;
    let mut inv = PlayerInventory::new();
    inv.set_slot(9, Some((dirt, 7)));
    inv.set_slot(36, Some((cobble, 3)));
    let addr = {
        inv.save_to_dir(&dir, "Hammer2", DEFAULT_SEED).unwrap();
        let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
        let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
        let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
        let config = NetConfig::new(100, "p60-hammer2".into(), Arc::new(AtomicUsize::new(0)))
            .with_view_distance(2)
            .with_chunk_cache(cache)
            .with_mutable_world(Arc::clone(&mutable))
            .with_drops(drops);
        spawn_server(config).await
    };
    let mut s = login_and_join(addr, "Hammer2", 2).await;
    let _ = read_content(&mut s).await;

    let mut slots: [Option<(i32, i32)>; 46] = [None; 46];
    slots[9] = Some((dirt, 7));
    slots[36] = Some((cobble, 3));

    let mut rng: u64 = 0xabcdef01_23456789;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let buttons = [0u8, 1, 2, 40];
    for i in 0..100 {
        let slot = 9 + (next() % 6) as i16;
        let button = buttons[(next() % 4) as usize];
        // 模型：swap slots[slot] ↔ hotbar/offhand（与服务端 click_swap_hotbar 同口径）。
        let hidx = match button {
            0..=8 => 36 + button as usize,
            40 => 45,
            _ => unreachable!(),
        };
        slots.swap(slot as usize, hidx);
        let mut b = Vec::new();
        write_varint(0, &mut b);
        write_varint(i as i32 + 1, &mut b);
        b.extend_from_slice(&slot.to_be_bytes());
        b.push(button);
        write_varint(packets::CLICK_SWAP as i32, &mut b);
        write_varint(0, &mut b);
        b.push(0);
        mc_network::framing::write_packet(&mut s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &b)
            .await
            .unwrap();
        let c = read_content(&mut s).await;
        for (idx, want) in slots.iter().enumerate() {
            assert_eq!(
                c.slots[idx],
                to_slot(want),
                "swap op {i}: slot {idx} diverged"
            );
        }
        assert_eq!(
            c.carried,
            packets::Slot::empty(),
            "swap op {i}: cursor must stay empty"
        );
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 窗口外点击（slot -999）：左键扔光标整栈，右键扔 1 个；光标清空且总数守恒
///（掉落物进世界 + 背包残留 = 原总数）。
#[tokio::test]
async fn window0_outside_click_drops_cursor() {
    let dir = std::env::temp_dir().join(format!("mc-p60-hammer3-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let dirt = mc_world::drops::ITEM_DIRT;
    let mut inv = PlayerInventory::new();
    inv.set_slot(9, Some((dirt, 10)));
    let addr = {
        inv.save_to_dir(&dir, "Hammer3", DEFAULT_SEED).unwrap();
        let mutable = Arc::new(MutableWorld::new(DEFAULT_SEED));
        let cache = Arc::new(ChunkCache::new(DEFAULT_SEED, 64).with_mutable(Arc::clone(&mutable)));
        let drops = Arc::new(DropState::new(dir.to_path_buf(), DEFAULT_SEED));
        let config = NetConfig::new(100, "p60-hammer3".into(), Arc::new(AtomicUsize::new(0)))
            .with_view_distance(2)
            .with_chunk_cache(cache)
            .with_mutable_world(Arc::clone(&mutable))
            .with_drops(drops);
        spawn_server(config).await
    };
    let mut s = login_and_join(addr, "Hammer3", 2).await;
    let _ = read_content(&mut s).await;

    // 拿起 10 个 → 窗口外右键扔 1 个 → 光标剩 9。
    send_click(&mut s, 1, 9, 0).await;
    let _ = read_content(&mut s).await;
    let mut b = Vec::new();
    write_varint(0, &mut b);
    write_varint(2, &mut b);
    b.extend_from_slice(&(-999i16).to_be_bytes());
    b.push(1);
    write_varint(packets::CLICK_PICKUP as i32, &mut b);
    write_varint(0, &mut b);
    b.push(0);
    mc_network::framing::write_packet(&mut s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &b)
        .await
        .unwrap();
    let c = read_content(&mut s).await;
    assert_eq!(
        c.carried,
        packets::Slot {
            components: Vec::new(),
            removed: Vec::new(),
            item_id: dirt,
            count: 9,
            potion: None
        }
    );
    // 窗口外左键扔整栈 → 光标清空。
    let mut b = Vec::new();
    write_varint(0, &mut b);
    write_varint(3, &mut b);
    b.extend_from_slice(&(-999i16).to_be_bytes());
    b.push(0);
    write_varint(packets::CLICK_PICKUP as i32, &mut b);
    write_varint(0, &mut b);
    b.push(0);
    mc_network::framing::write_packet(&mut s, packets::PLAY_CLICK_CONTAINER_C2S_ID, &b)
        .await
        .unwrap();
    let c = read_content(&mut s).await;
    assert_eq!(c.carried, packets::Slot::empty());
    assert!(c.slots.iter().all(|sl| *sl == packets::Slot::empty()));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}
