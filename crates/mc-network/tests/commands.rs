//! P87：命令声明 e2e（Join 后收到 Commands 0x10，15 节点可解）。
//! 与 P83 `recipe_book.rs` 同形：显式 `.with_commands(true)`——旧入口默认关闭，
//! 保证既有包流一字不变。无 drops/hub 配置（Join 序列干净，内容静态直写）。
mod common;

use common::*;
use mc_network::{NetConfig, PlayEvent, COMMANDS_LITERAL_NAMES, COMMANDS_NODE_COUNT};
use mc_protocol::packets;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

/// 循环读直到 0x10 Commands 到达（Join 包流之后，包序确定只有它）。
async fn read_commands_until(
    stream: &mut tokio::net::TcpStream,
    who: &str,
) -> packets::Commands {
    for _ in 0..8 {
        let (id, payload) = read_frame_timeout(stream, Duration::from_secs(10)).await.unwrap();
        if id == packets::PLAY_COMMANDS_S2C_ID {
            assert_eq!(id, 0x10, "commands packet id must be 16 (0x10)");
            let (v, used) = packets::Commands::decode_body(&payload).unwrap();
            assert_eq!(used, payload.len(), "Commands body must be consumed exactly");
            return v;
        }
    }
    panic!("{who} never received Commands");
}

#[tokio::test]
async fn join_sends_15_node_command_tree() {
    let (tx, _rx) = crossbeam_channel::unbounded::<PlayEvent>();
    let config = NetConfig::new(100, "p87-commands".into(), Arc::new(AtomicUsize::new(0)))
        .with_view_distance(2)
        .with_play_events(tx)
        .with_commands(true);
    let addr = spawn_server(config).await;

    let mut a = login_and_join(addr, "CmdPlayer", 2).await;
    let v = read_commands_until(&mut a, "A(commands)").await;
    // exact 节点数双 pin（字面量 + 常量 + 真相源三者一致）。
    assert_eq!(v.nodes.len(), 15);
    assert_eq!(v.nodes.len(), COMMANDS_NODE_COUNT);
    assert_eq!(v.nodes.len(), mc_commands::BUILTIN_COMMAND_NODE_COUNT);
    assert_eq!(v.root, 0);
    // 根直连 7 个 literal，名与命令表一致（顺序即真相源顺序）。
    assert_eq!(v.nodes[0].children.len(), 7);
    let mut literals = Vec::new();
    for &idx in &v.nodes[0].children {
        let n = &v.nodes[idx as usize];
        assert_eq!(n.node_type, packets::CommandNodeType::Literal);
        literals.push(n.name.clone().unwrap());
    }
    assert_eq!(
        literals,
        COMMANDS_LITERAL_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    );
    assert_eq!(
        literals,
        mc_commands::BUILTIN_COMMAND_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>()
    );
    for required in ["gamemode", "weather", "time", "say", "help", "op"] {
        assert!(literals.contains(&required.to_string()), "missing {required}");
    }
    // 参数分支可解：time 整数有界 + say 贪婪 + gamerule bool 链。
    let find_arg = |lit: &str| {
        let li = v.nodes[0].children
            [COMMANDS_LITERAL_NAMES.iter().position(|&n| n == lit).unwrap()];
        let ai = v.nodes[li as usize].children[0];
        v.nodes[ai as usize].clone()
    };
    assert!(matches!(
        find_arg("time").parser,
        Some(packets::ArgParser::Integer { min: Some(0), max: Some(24000) })
    ));
    assert!(matches!(
        find_arg("say").parser,
        Some(packets::ArgParser::String(packets::StringArgType::GreedyPhrase))
    ));
    let gamerule = find_arg("gamerule");
    assert!(matches!(
        gamerule.parser,
        Some(packets::ArgParser::String(packets::StringArgType::SingleWord))
    ));
    let value = &v.nodes[gamerule.children[0] as usize];
    assert!(matches!(value.parser, Some(packets::ArgParser::Bool)));
}
