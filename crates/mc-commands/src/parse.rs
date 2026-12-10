//! parse: P95 Brigadier 式最简解析 + 字面前缀补全（真相源仍是 `BUILTIN_COMMAND_SPECS`）。
//!
//! 口径（最小可用，不是完整 Brigadier）：
//! - 按已声明节点树顺序消费 token：literal 名不区分大小写匹配后规范化为
//!   声明名；argument 按 `CommandArg` 校验（SingleWord 单 token、Greedy 吃掉
//!   剩余全部并以单空格连接、Integer 有界解析、Bool 只认 true/false）。
//! - gamerule 例外：声明树是 `rule -> value:bool` 两段链，但执行层同时接受
//!   单段查询（`/gamerule <rule>` = get，现行子集）；其余命令缺参/多参报错。
//! - 引号短语（quotable string）不做：声明树里没有用 QuotablePhrase 的参数。
//! - 补全（`suggest_command`）：光标恒在文本末（wire 请求只有 ID+文本，无光标位
//!   字段）。首词按 7 个 literal 前缀补；参数位只补字面量取值
//!   （gamemode 模式名、weather 类型、gamerule 规则名与 true/false）。
//!   非字面量后补（residual）：`op` 玩家名、time 整数、say 贪婪文本恒空候选。
//!   `start`/`length` 是含前导 `/` 的原文中最后一个 token 的字节偏移/字节长
//!   （与 Pumpkin `handle_command_suggestion` 的范围口径一致）；无前导 `/`
//!   时按原文自身坐标。
//!
//! 本模块纯函数：不碰 socket、不碰状态；执行落点在 `mc-network` 的 logic 侧。

use super::{CommandArg, BUILTIN_COMMAND_SPECS};

/// 解析成功：规范命令名 + 位置参数（已按参数 kind 校验，Greedy 已合并为一段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommand {
    pub name: String,
    pub args: Vec<String>,
}

/// 解析失败（执行层据此回失败反馈，绝不断线）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandParseError {
    Empty,
    UnknownCommand(String),
    MissingArgument {
        command: String,
        arg: String,
    },
    UnexpectedArgument {
        command: String,
        arg: String,
    },
    InvalidInteger {
        arg: String,
        value: String,
        min: i32,
        max: i32,
    },
    InvalidBool {
        value: String,
    },
}

impl CommandParseError {
    /// 玩家可见的失败反馈文本（英文，与服务端既有公告口径一致）。
    pub fn feedback(&self) -> String {
        match self {
            Self::Empty => "Empty command".to_string(),
            Self::UnknownCommand(name) => format!("Unknown command: {name}"),
            Self::MissingArgument { command, arg } => {
                format!("Missing argument <{arg}>. Usage: {}", usage_of(command))
            }
            Self::UnexpectedArgument { command, arg } => {
                format!("Unexpected argument '{arg}'. Usage: {}", usage_of(command))
            }
            Self::InvalidInteger {
                arg,
                value,
                min,
                max,
            } => {
                format!("Invalid integer for <{arg}>: '{value}' (expected {min}..={max})")
            }
            Self::InvalidBool { value } => {
                format!("Invalid bool value: '{value}' (expected true|false)")
            }
        }
    }
}

/// 由声明树生成用法串（gamerule 的 value 段对外同时是可选查询，标 `[value]`）。
pub fn usage_of(command: &str) -> String {
    let Some(spec) = BUILTIN_COMMAND_SPECS.iter().find(|s| s.name == command) else {
        return format!("/{command}");
    };
    let mut out = format!("/{}", spec.name);
    for (i, arg) in spec.args.iter().enumerate() {
        if spec.name == "gamerule" && i == 1 {
            out.push_str(&format!(" [{}]", arg.name));
        } else {
            out.push_str(&format!(" <{}>", arg.name));
        }
    }
    out
}

/// 已声明的 bool 型 gamerule 子集（名 + vanilla 缺省值）。
///
/// 现状子集（P95）：此前全仓无任何 gamerule 状态，本表 + 执行层进程内存储
/// 一起构成 get/set 的最小真值；尚未接入玩法系统（见 `command_exec` 头注释）。
pub const GAMERULE_BOOL_RULES: &[(&str, bool)] = &[
    ("doDaylightCycle", true),
    ("doWeatherCycle", true),
    ("doFireTick", true),
    ("keepInventory", false),
    ("mobGriefing", true),
    ("doMobSpawning", true),
    ("doTraderSpawning", true),
    ("doPatrolSpawning", true),
    ("commandBlockOutput", true),
    ("showDeathMessages", true),
    ("reducedDebugInfo", false),
    ("immediateRespawn", false),
];

/// 按声明树解析聊天命令文本（允许带一个前导 `/`，C2S wire 本身不带）。
pub fn parse_command(input: &str) -> Result<ParsedCommand, CommandParseError> {
    let text = input.trim();
    let text = text.strip_prefix('/').unwrap_or(text).trim();
    if text.is_empty() {
        return Err(CommandParseError::Empty);
    }
    let mut tokens = text.split_whitespace();
    let name_token = tokens.next().unwrap_or_default();
    let Some(spec) = BUILTIN_COMMAND_SPECS
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(name_token))
    else {
        return Err(CommandParseError::UnknownCommand(name_token.to_string()));
    };
    let command = spec.name.to_string();
    let mut rest: Vec<String> = tokens.map(str::to_string).collect();
    let mut args: Vec<String> = Vec::new();
    for (i, arg) in spec.args.iter().enumerate() {
        if matches!(arg.kind, CommandArg::Greedy) {
            if rest.is_empty() {
                return Err(CommandParseError::MissingArgument {
                    command: command.clone(),
                    arg: arg.name.to_string(),
                });
            }
            args.push(rest.join(" "));
            rest.clear();
            break;
        }
        let Some(token) = rest.first().cloned() else {
            // gamerule 单段查询：只给 rule 不给 value 合法（get 子集）。
            if spec.name == "gamerule" && i == 1 {
                break;
            }
            return Err(CommandParseError::MissingArgument {
                command: command.clone(),
                arg: arg.name.to_string(),
            });
        };
        rest.remove(0);
        match arg.kind {
            CommandArg::SingleWord | CommandArg::Greedy => args.push(token),
            CommandArg::Integer { min, max } => {
                let value: i32 = token
                    .parse()
                    .map_err(|_| CommandParseError::InvalidInteger {
                        arg: arg.name.to_string(),
                        value: token.clone(),
                        min,
                        max,
                    })?;
                if value < min || value > max {
                    return Err(CommandParseError::InvalidInteger {
                        arg: arg.name.to_string(),
                        value: token,
                        min,
                        max,
                    });
                }
                args.push(value.to_string());
            }
            CommandArg::Bool => {
                if token.eq_ignore_ascii_case("true") {
                    args.push("true".to_string());
                } else if token.eq_ignore_ascii_case("false") {
                    args.push("false".to_string());
                } else {
                    return Err(CommandParseError::InvalidBool { value: token });
                }
            }
        }
    }
    if let Some(extra) = rest.first() {
        return Err(CommandParseError::UnexpectedArgument {
            command,
            arg: extra.clone(),
        });
    }
    Ok(ParsedCommand {
        name: command,
        args,
    })
}

/// 补全结果：替换范围（原文坐标）+ 候选（声明顺序）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestOutcome {
    pub start: i32,
    pub length: i32,
    pub matches: Vec<String>,
}

fn prefix_matches<'a>(partial: &str, values: impl Iterator<Item = &'a str>) -> Vec<String> {
    let needle = partial.to_ascii_lowercase();
    values
        .filter(|v| v.to_ascii_lowercase().starts_with(&needle))
        .map(str::to_string)
        .collect()
}

/// 按声明树做前缀补全；`text` 是 wire 原文（通常含前导 `/`，光标在文末）。
pub fn suggest_command(text: &str) -> CommandSuggestOutcome {
    let (body, offset) = match text.strip_prefix('/') {
        Some(rest) => (rest, 1usize),
        None => (text, 0usize),
    };
    let (preceding, partial) = match body.rfind(|c: char| c.is_whitespace()) {
        Some(idx) => {
            let after = idx + body[idx..].chars().next().map(char::len_utf8).unwrap_or(0);
            (&body[..idx], &body[after..])
        }
        None => ("", body),
    };
    let preceding_tokens: Vec<&str> = preceding.split_whitespace().collect();
    let start = (offset + body.len() - partial.len()) as i32;
    let length = partial.len() as i32;
    let matches = if preceding_tokens.is_empty() {
        prefix_matches(partial, BUILTIN_COMMAND_SPECS.iter().map(|s| s.name))
    } else {
        let first = preceding_tokens[0];
        let spec = BUILTIN_COMMAND_SPECS
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(first));
        let arg_idx = preceding_tokens.len() - 1;
        if spec.is_none() || arg_idx >= spec.map(|s| s.args.len()).unwrap_or(0) {
            Vec::new()
        } else {
            let spec = spec.unwrap();
            match (spec.name, arg_idx) {
                ("gamemode", 0) => prefix_matches(partial, ["survival", "creative"].into_iter()),
                ("weather", 0) => prefix_matches(partial, ["clear", "rain", "thunder"].into_iter()),
                ("gamerule", 0) => {
                    prefix_matches(partial, GAMERULE_BOOL_RULES.iter().map(|(n, _)| *n))
                }
                ("gamerule", 1) => prefix_matches(partial, ["true", "false"].into_iter()),
                // time(整数)/say(贪婪)/op(玩家名)：非字面量补全后补，恒空。
                _ => Vec::new(),
            }
        }
    };
    CommandSuggestOutcome {
        start,
        length,
        matches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_all_declared_commands() {
        assert_eq!(
            parse_command("gamemode creative").unwrap(),
            ParsedCommand {
                name: "gamemode".into(),
                args: vec!["creative".into()]
            }
        );
        // 带前导斜杠 / 大小写命令名都规范化到声明名。
        assert_eq!(
            parse_command("/GameMode Survival").unwrap().name,
            "gamemode"
        );
        assert_eq!(parse_command("weather rain").unwrap().args, vec!["rain"]);
        assert_eq!(parse_command("time 13000").unwrap().args, vec!["13000"]);
        assert_eq!(parse_command("time 0").unwrap().args, vec!["0"]);
        assert_eq!(parse_command("time 24000").unwrap().args, vec!["24000"]);
        assert_eq!(parse_command("help").unwrap().args, Vec::<String>::new());
        assert_eq!(parse_command("op Steve").unwrap().args, vec!["Steve"]);
        // say 贪婪：吃掉剩余全部并规范为空格连接。
        assert_eq!(
            parse_command("say hello   brave world").unwrap().args,
            vec!["hello brave world"]
        );
        // gamerule set 双段 + get 单段都合法（get 是现状子集）。
        assert_eq!(
            parse_command("gamerule keepInventory true").unwrap().args,
            vec!["keepInventory", "true"]
        );
        assert_eq!(
            parse_command("gamerule keepInventory").unwrap().args,
            vec!["keepInventory"]
        );
    }

    #[test]
    fn parse_rejects_unknown_missing_extra_and_bad_values() {
        assert_eq!(parse_command(""), Err(CommandParseError::Empty));
        assert_eq!(parse_command("   "), Err(CommandParseError::Empty));
        assert_eq!(parse_command("/"), Err(CommandParseError::Empty));
        assert!(matches!(
            parse_command("fly high"),
            Err(CommandParseError::UnknownCommand(ref n)) if n == "fly"
        ));
        assert!(matches!(
            parse_command("gamemode"),
            Err(CommandParseError::MissingArgument { ref command, ref arg })
                if command == "gamemode" && arg == "mode"
        ));
        assert!(matches!(
            parse_command("gamemode creative extra"),
            Err(CommandParseError::UnexpectedArgument { ref command, ref arg })
                if command == "gamemode" && arg == "extra"
        ));
        assert!(matches!(
            parse_command("help please"),
            Err(CommandParseError::UnexpectedArgument { .. })
        ));
        assert!(matches!(
            parse_command("time -1"),
            Err(CommandParseError::InvalidInteger {
                min: 0,
                max: 24000,
                ..
            })
        ));
        assert!(matches!(
            parse_command("time 24001"),
            Err(CommandParseError::InvalidInteger { .. })
        ));
        assert!(matches!(
            parse_command("time day"),
            Err(CommandParseError::InvalidInteger { ref value, .. }) if value == "day"
        ));
        assert!(matches!(
            parse_command("gamerule keepInventory yes"),
            Err(CommandParseError::InvalidBool { ref value }) if value == "yes"
        ));
        assert!(matches!(
            parse_command("say"),
            Err(CommandParseError::MissingArgument { ref arg, .. }) if arg == "message"
        ));
        // 未知命令反馈文本含原名（执行层直接发给执行者）。
        assert!(parse_command("fly").unwrap_err().feedback().contains("fly"));
        assert!(parse_command("gamemode")
            .unwrap_err()
            .feedback()
            .contains("/gamemode <mode>"));
        assert_eq!(usage_of("gamerule"), "/gamerule <rule> [value]");
        assert_eq!(usage_of("help"), "/help");
    }

    #[test]
    fn suggest_first_word_literals_with_range() {
        let out = suggest_command("/gamem");
        assert_eq!(out.matches, vec!["gamemode"]);
        assert_eq!((out.start, out.length), (1, 5));
        let out = suggest_command("/");
        assert_eq!(out.matches.len(), 7);
        assert_eq!((out.start, out.length), (1, 0));
        let out = suggest_command("/g");
        assert_eq!(out.matches, vec!["gamemode", "gamerule"]);
        // 大小写不敏感前缀（候选恒规范小写）。
        assert_eq!(suggest_command("/GA").matches, vec!["gamemode", "gamerule"]);
        // 无前导斜杠按原文坐标。
        let out = suggest_command("he");
        assert_eq!(out.matches, vec!["help"]);
        assert_eq!((out.start, out.length), (0, 2));
        // 未知首词无候选。
        assert!(suggest_command("/zzz").matches.is_empty());
    }

    #[test]
    fn suggest_argument_literals_with_range() {
        let out = suggest_command("/gamemode c");
        assert_eq!(out.matches, vec!["creative"]);
        assert_eq!((out.start, out.length), (10, 1));
        let out = suggest_command("/gamemode ");
        assert_eq!(out.matches, vec!["survival", "creative"]);
        assert_eq!((out.start, out.length), (10, 0));
        let out = suggest_command("/weather th");
        assert_eq!(out.matches, vec!["thunder"]);
        assert_eq!((out.start, out.length), (9, 2));
        let out = suggest_command("/gamerule keep");
        assert_eq!(out.matches, vec!["keepInventory"]);
        let out = suggest_command("/gamerule keepInventory f");
        assert_eq!(out.matches, vec!["false"]);
        // 非字面量参数恒空候选但范围仍正确（time/say/op/help 越界）。
        let out = suggest_command("/time 12");
        assert!(out.matches.is_empty());
        assert_eq!((out.start, out.length), (6, 2));
        assert!(suggest_command("/say hello").matches.is_empty());
        assert!(suggest_command("/op St").matches.is_empty());
        assert!(suggest_command("/help ").matches.is_empty());
        assert!(suggest_command("/gamemode creative x").matches.is_empty());
        assert!(suggest_command("/unknown x").matches.is_empty());
    }
}
