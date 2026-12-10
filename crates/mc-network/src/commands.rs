//! commands: P87 Commands S2C Join 下发（只兼容 26.3/777）。
//!
//! 口径（最小可用，字段含义见 `mc_protocol::packets::play_commands`）：
//! Join 完成后给本连接直写一次 `Commands`（0x10）：节点由
//! `mc-commands::BUILTIN_COMMAND_SPECS` 生成（root + 7 literal + 7 argument =
//! 15 节点，gamerule 为 rule → value 两段链；string/integer/bool 全覆盖，
//! string 参数带 `minecraft:ask_server` 起步）。内容对所有连接相同，直接走本人
//! socket 直写，不进 hub 合并队列（与 P82 0x41 / P83 配方书同形）。
//!
//! 开关 `commands` 默认关闭，旧包流逐字节不变；生产入口显式打开。
//! P95 起 C2S `chat_command`（0x07）执行与补全响应归 `login_route::command_exec`
//! （独立开关 `command_execute`，逻辑见该模块头）。

use mc_protocol::packets::{
    ArgParser, CommandNode, Commands, StringArgType, COMMAND_SUGGESTION_ASK_SERVER,
};

/// 生产声明树节点数（root 1 + literal 7 + argument 7；与 `mc-commands` 双 pin）。
pub const COMMANDS_NODE_COUNT: usize = mc_commands::BUILTIN_COMMAND_NODE_COUNT;

/// 顶层 literal 名（按声明顺序；与 `mc-commands` 双 pin，e2e 复核一致）。
pub const COMMANDS_LITERAL_NAMES: &[&str] = mc_commands::BUILTIN_COMMAND_NAMES;

/// 由 `mc-commands` 真相源生成 15 节点声明树（顺序固定：root → literal/argument 交错）。
pub fn commands_tree() -> Commands {
    let mut nodes: Vec<CommandNode> = Vec::with_capacity(COMMANDS_NODE_COUNT);
    // root 先占位，children 建完后回填。
    nodes.push(CommandNode::root(vec![]));
    let mut root_children = Vec::new();
    for spec in mc_commands::BUILTIN_COMMAND_SPECS {
        let lit_idx = nodes.len() as i32;
        root_children.push(lit_idx);
        if spec.args.is_empty() {
            nodes.push(CommandNode::literal(spec.name, true, vec![]));
            continue;
        }
        // literal 先占位（executable=false，有参数时不可裸跑）。
        nodes.push(CommandNode::literal(spec.name, false, vec![]));
        let mut parent = lit_idx as usize;
        for (i, arg) in spec.args.iter().enumerate() {
            let last = i + 1 == spec.args.len();
            let idx = nodes.len() as i32;
            nodes[parent].children.push(idx);
            // 中间段不可执行（须继续接下一段），末段可执行。
            let executable = last;
            let parser = match arg.kind {
                mc_commands::CommandArg::SingleWord => {
                    ArgParser::String(StringArgType::SingleWord)
                }
                mc_commands::CommandArg::Greedy => {
                    ArgParser::String(StringArgType::GreedyPhrase)
                }
                mc_commands::CommandArg::Integer { min, max } => {
                    ArgParser::Integer { min: Some(min), max: Some(max) }
                }
                mc_commands::CommandArg::Bool => ArgParser::Bool,
            };
            let suggestions = if arg.suggest {
                Some(COMMAND_SUGGESTION_ASK_SERVER.to_string())
            } else {
                None
            };
            nodes.push(CommandNode::argument(arg.name, executable, vec![], parser, suggestions));
            parent = idx as usize;
        }
    }
    nodes[0].children = root_children;
    Commands { nodes, root: 0 }
}

/// Join 下发的 Commands 包体（15 节点精确编码）。
pub fn commands_body() -> Vec<u8> {
    let mut body = Vec::new();
    commands_tree().encode_body(&mut body);
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use mc_protocol::packets::CommandNodeType;

    #[test]
    fn tree_has_exactly_15_nodes_with_required_literals() {
        let tree = commands_tree();
        assert_eq!(tree.nodes.len(), COMMANDS_NODE_COUNT);
        assert_eq!(tree.nodes.len(), 15);
        assert_eq!(tree.root, 0);
        // root 直连 7 个 literal（顺序即真相源顺序）。
        assert_eq!(tree.nodes[0].children.len(), 7);
        let mut literals = Vec::new();
        for &idx in &tree.nodes[0].children {
            let n = &tree.nodes[idx as usize];
            assert_eq!(n.node_type, CommandNodeType::Literal);
            literals.push(n.name.clone().unwrap());
        }
        assert_eq!(
            literals,
            COMMANDS_LITERAL_NAMES.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        );
        for required in ["gamemode", "weather", "time", "say", "help", "op"] {
            assert!(literals.contains(&required.to_string()), "missing {required}");
        }
        // help 无参数可裸跑；其余 literal 恰好各有 1 个直连 argument（gamerule 为链）。
        for &idx in &tree.nodes[0].children {
            let n = &tree.nodes[idx as usize];
            if n.name.as_deref() == Some("help") {
                assert!(n.executable && n.children.is_empty());
            } else if n.name.as_deref() == Some("gamerule") {
                assert!(!n.executable && n.children.len() == 1);
            } else {
                assert!(!n.executable && n.children.len() == 1);
            }
        }
        // gamerule 两段链：rule（string+建议，不可执行）→ value（bool，可执行）。
        let gamerule_idx =
            tree.nodes[0].children[COMMANDS_LITERAL_NAMES.iter().position(|&n| n == "gamerule").unwrap()];
        let rule_idx = tree.nodes[gamerule_idx as usize].children[0];
        let rule = &tree.nodes[rule_idx as usize];
        assert_eq!(rule.name.as_deref(), Some("rule"));
        assert!(matches!(rule.parser, Some(ArgParser::String(StringArgType::SingleWord))));
        assert_eq!(rule.suggestions.as_deref(), Some("minecraft:ask_server"));
        assert!(!rule.executable && rule.children.len() == 1);
        let value = &tree.nodes[rule.children[0] as usize];
        assert_eq!(value.name.as_deref(), Some("value"));
        assert!(matches!(value.parser, Some(ArgParser::Bool)));
        assert!(value.executable && value.children.is_empty());
        // time 整数有界 0..=24000；say 贪婪无建议（双分支覆盖）。
        let find_arg = |lit: &str| {
            let li = tree.nodes[0].children[COMMANDS_LITERAL_NAMES.iter().position(|&n| n == lit).unwrap()];
            let ai = tree.nodes[li as usize].children[0];
            tree.nodes[ai as usize].clone()
        };
        assert!(matches!(
            find_arg("time").parser,
            Some(ArgParser::Integer { min: Some(0), max: Some(24000) })
        ));
        let say = find_arg("say");
        assert!(matches!(
            say.parser,
            Some(ArgParser::String(StringArgType::GreedyPhrase))
        ));
        assert!(say.suggestions.is_none());
    }

    #[test]
    fn production_body_decodes_exactly() {
        let body = commands_body();
        let (got, used) = Commands::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, commands_tree());
        assert_eq!(got.nodes.len(), 15);
    }
}
