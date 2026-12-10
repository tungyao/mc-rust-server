//! mc-commands: Brigadier-like 命令图，抄 FerrumC graph
//!
//! P87：本文件是服务端声明树（`Commands` S2C）的唯一真相源。
//! 后台已落地命令（`/api/gamemode|weather|time|say` 等）在这里登记为
//! 顶层 literal；`mc-network::commands` 按本表生成 15 节点声明树
//! （root + 7 literal + 7 argument，gamerule 为两段链），协议编解码在
//! `mc-protocol::packets::play_commands`。
//! P95：C2S `chat_command` 真执行 + 补全的解析/建议纯逻辑在 `parse` 子模块
//! （仍以本表为真相源）；执行落点在 `mc-network` logic 侧。
use std::collections::HashMap;

pub mod parse;

pub use parse::{
    parse_command, suggest_command, usage_of, CommandParseError, CommandSuggestOutcome,
    ParsedCommand, GAMERULE_BOOL_RULES,
};

#[derive(Debug, Default)]
pub struct CommandGraph {
    pub commands: HashMap<String, String>,
}

impl CommandGraph {
    pub fn register(&mut self, name: &str, desc: &str) {
        self.commands.insert(name.to_string(), desc.to_string());
    }
}

/// 声明树参数形状（与 `mc-protocol` 白名单 parser 一一对应）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandArg {
    /// `brigadier:string` 单词（如模式名/玩家名）。
    SingleWord,
    /// `brigadier:string` 贪婪短语（吃掉剩余全部，如 say 内容）。
    Greedy,
    /// `brigadier:integer`（如 time 刻度，含 min/max）。
    Integer { min: i32, max: i32 },
    /// `brigadier:bool`（如 gamerule 值）。
    Bool,
}

/// 单条顶层命令规格（literal 名 + 可选参数链）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub desc: &'static str,
    /// 参数链：外层为第一段 argument，gamerule 用两段（rule → value）。
    pub args: &'static [CommandArgSpec],
}

/// 单段 argument 规格（参数名 + 类型 + 是否带 `ask_server` 建议）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandArgSpec {
    pub name: &'static str,
    pub kind: CommandArg,
    pub suggest: bool,
}

/// P87 生产声明树：7 个顶层 literal（顺序固定，网络层按此顺序建节点）。
/// gamemode/weather/time/say/help/op 为任务要求的最小集合，
/// gamerule（rule → value:bool 两段链）覆盖 bool + 参数链分支。
pub const BUILTIN_COMMAND_SPECS: &[CommandSpec] = &[
    CommandSpec {
        name: "gamemode",
        desc: "切换模式（后台 /api/gamemode 同源）",
        args: &[CommandArgSpec { name: "mode", kind: CommandArg::SingleWord, suggest: true }],
    },
    CommandSpec {
        name: "weather",
        desc: "切换天气（后台 /api/weather 同源）",
        args: &[CommandArgSpec { name: "type", kind: CommandArg::SingleWord, suggest: true }],
    },
    CommandSpec {
        name: "time",
        desc: "设置时间（后台 /api/time 同源）",
        args: &[CommandArgSpec {
            name: "value",
            kind: CommandArg::Integer { min: 0, max: 24000 },
            suggest: false,
        }],
    },
    CommandSpec {
        name: "say",
        desc: "全服广播（后台 /api/say 同源）",
        args: &[CommandArgSpec { name: "message", kind: CommandArg::Greedy, suggest: false }],
    },
    CommandSpec { name: "help", desc: "列出命令", args: &[] },
    CommandSpec {
        name: "op",
        desc: "授权玩家",
        args: &[CommandArgSpec { name: "player", kind: CommandArg::SingleWord, suggest: true }],
    },
    CommandSpec {
        name: "gamerule",
        desc: "规则开关（bool 链 showcase）",
        args: &[
            CommandArgSpec { name: "rule", kind: CommandArg::SingleWord, suggest: true },
            CommandArgSpec { name: "value", kind: CommandArg::Bool, suggest: false },
        ],
    },
];

/// 生产声明树节点数（root 1 + literal 7 + argument 7 = 15，单测与联动层双 pin）。
pub const BUILTIN_COMMAND_NODE_COUNT: usize = 15;

/// 顶层 literal 名（按声明顺序；联动层与 e2e 双 pin）。
pub const BUILTIN_COMMAND_NAMES: &[&str] =
    &["gamemode", "weather", "time", "say", "help", "op", "gamerule"];

/// 默认命令图：登记全部顶层 literal（名 → 描述）。
pub fn builtin_command_graph() -> CommandGraph {
    let mut g = CommandGraph::default();
    for spec in BUILTIN_COMMAND_SPECS {
        g.register(spec.name, spec.desc);
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_specs_cover_required_literals_and_parsers() {
        let names: Vec<&str> = BUILTIN_COMMAND_SPECS.iter().map(|s| s.name).collect();
        assert_eq!(names, BUILTIN_COMMAND_NAMES);
        for required in ["gamemode", "weather", "time", "say", "help", "op"] {
            assert!(names.contains(&required), "missing required literal {required}");
        }
        // 参数分支：string 单词/贪婪 + integer 有界 + bool + 两段链 + 建议起步。
        let has_single = BUILTIN_COMMAND_SPECS.iter().flat_map(|s| s.args).any(|a| {
            matches!(a.kind, CommandArg::SingleWord) && a.suggest
        });
        let has_greedy = BUILTIN_COMMAND_SPECS.iter().flat_map(|s| s.args).any(|a| {
            matches!(a.kind, CommandArg::Greedy)
        });
        let has_int = BUILTIN_COMMAND_SPECS.iter().flat_map(|s| s.args).any(|a| {
            matches!(a.kind, CommandArg::Integer { min: 0, max: 24000 })
        });
        let has_bool =
            BUILTIN_COMMAND_SPECS.iter().flat_map(|s| s.args).any(|a| {
                matches!(a.kind, CommandArg::Bool)
            });
        assert!(has_single && has_greedy && has_int && has_bool);
        assert_eq!(
            BUILTIN_COMMAND_SPECS.iter().find(|s| s.name == "gamerule").unwrap().args.len(),
            2
        );
        assert_eq!(BUILTIN_COMMAND_NODE_COUNT, 15);
        let g = builtin_command_graph();
        assert_eq!(g.commands.len(), 7);
        for n in BUILTIN_COMMAND_NAMES {
            assert!(g.commands.contains_key(*n));
        }
    }
}
