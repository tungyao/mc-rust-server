//! play_commands: P87 Commands S2C（只兼容 26.3/777）。
//!
//! 口径（最小可用，不是全特性；离线兜底已标出，真机抓包待补跑）：
//! - 包号：本仓库 `data/777/packets.json`（`clientbound.play/commands` = 16 =
//!   `0x10`）+ minecraft.wiki 777 Play 表同值交叉确认。ID 由 `mc-registry`
//!   生成表编译期派生，不手写字节。Pumpkin 生成表 `packet.rs` 的 `COMMANDS`
//!   本轮尝试现拉失败（本环境 DNS 不通，`curl raw.githubusercontent.com`
//!   直接 `Could not resolve host`），残留：联网后重拉
//!   `pumpkin-protocol/.../client/play/commands.rs` 与 `packet.rs` 复核字节。
//! - 包体（wiki 26.3 `Commands` 页布局；Pumpkin 真值待联网复核，偏差已标出）：
//!   `VarInt 节点数 + 节点数组 + VarInt root index`。每节点：
//!   `flags u8`（`0x03` type：0 root / 1 literal / 2 argument；`0x04` executable；
//!   `0x08` has redirect；`0x10` has suggestions；`0x20/0x40/0x80` 保留须为 0）+
//!   `VarInt children 数 + VarInt 索引数组` +
//!   （has redirect 时）`VarInt redirect` +
//!   （type 1/2 时）`name String` +
//!   （type 2 时）`parser VarInt（COMMAND_ARGUMENT_TYPE 注册表 id）+ 按 info 的 props` +
//!   （has suggestions 时）`suggestions String`（如 `minecraft:ask_server`）。
//! - parser 白名单（本服最小可用；jar 真值，2026-11-30 `javap -c` 直读 `26.3.jar`，
//!   旧 String 口径已证伪）：argument 节点载荷 = `name String` + `parser VarInt`
//!   （`COMMAND_ARGUMENT_TYPE` 注册表 id，`ArgumentTypeInfos.bootstrap` 注册顺序）+
//!   按 info 的 props + （flags `0x10` 时）`suggestions Identifier`。
//!   注册顺序（id 即注册下标）：`brigadier:bool`=0 / `brigadier:float`=1 /
//!   `brigadier:double`=2 / `brigadier:integer`=3 / `brigadier:long`=4 /
//!   `brigadier:string`=5 / `entity`=6 …（本服白名单只用 0/3/5，`minecraft:*` 系拒绝）。
//!   旧代码把 parser 名当 String 直写，原版按 VarInt 读注册表 id 即错位崩溃。
//! - parser props（jar 真值，与旧实现一致，无需改动）：bool 无载荷；
//!   string = `writeEnum`（VarInt 序号 0 single / 1 quotable / 2 greedy）；
//!   integer/float/double/long = flags u8（`0x01` min / `0x02` max）+ BE 定长界值
//!   （`writeInt/writeFloat/writeDouble/writeLong`）。
//! - 建议：`minecraft:ask_server` 走 Identifier 线形（与 String 同字节），flags `0x10`
//!   成立时必写；literal 只有名 String；root 无 stub（与旧实现一致）。
//! - 防炸包上限：节点数 `0..=256`、每节点 children 数 `0..=32`、children/redirect/
//!   root 索引须落在 `[0, 节点数)`；负数/越界/保留 flag 位/类型错配（root 带名、
//!   literal 带 parser、argument 缺 parser）一律整包拒绝。空树（0 节点）拒绝
//!   （root 无从索引；本服恒发 15 节点树）。
//! - component 不涉及（本包无 component 段）；名字/identifier 走普通 String
//!
//! 残留：`minecraft:*` parser 全系；redirect 重定向树。
//! （P95 起 `command_suggestions` 0x0F 按需补全与 C2S `chat_command` 执行在
//! `play_command_execute.rs` + `mc-network::command_exec`，本文件只管声明树。）

use crate::packets::codec::{
    decode_string, encode_packet, encode_string, read_f32_be, read_f64_be, read_i32_be,
    read_i64_be, write_f32_be, write_f64_be, write_i32_be, write_i64_be,
};
use crate::{read_varint, write_varint, ProtocolError};

/// S2C Commands：`commands`（777 clientbound play = 16 = 0x10）。
pub const PLAY_COMMANDS_S2C_ID: i32 = super::packet_id("clientbound.play", "commands");

/// 节点数上限（防炸包；本服生产树 15 节点，远低于此）。
pub const MAX_COMMAND_NODES: usize = 256;
/// 单节点 children 数上限（防炸包；本服 root 7 个，远低于此）。
pub const MAX_COMMAND_CHILDREN: usize = 32;

/// 建议类型：服务端补全（本服 string 参数统一用它起步）。
pub const COMMAND_SUGGESTION_ASK_SERVER: &str = "minecraft:ask_server";

/// parser id：无载荷布尔。
pub const PARSER_BRIGADIER_BOOL: &str = "brigadier:bool";
/// parser id：字符串（载荷 VarInt 0/1/2）。
pub const PARSER_BRIGADIER_STRING: &str = "brigadier:string";
/// parser id：32 位整数（载荷 flags + 可选 i32 BE）。
pub const PARSER_BRIGADIER_INTEGER: &str = "brigadier:integer";
/// parser id：单精度浮点（载荷 flags + 可选 f32 BE）。
pub const PARSER_BRIGADIER_FLOAT: &str = "brigadier:float";
/// parser id：双精度浮点（载荷 flags + 可选 f64 BE）。
pub const PARSER_BRIGADIER_DOUBLE: &str = "brigadier:double";
/// parser id：64 位整数（载荷 flags + 可选 i64 BE）。
pub const PARSER_BRIGADIER_LONG: &str = "brigadier:long";

/// brigadier:string 类型：单个词。
pub const STRING_ARG_SINGLE_WORD: i32 = 0;
/// brigadier:string 类型：可引用短语。
pub const STRING_ARG_QUOTABLE_PHRASE: i32 = 1;
/// brigadier:string 类型：贪婪短语（吃掉剩余全部）。
pub const STRING_ARG_GREEDY_PHRASE: i32 = 2;

/// 节点类型（flags 低 2 位；3 保留，解码拒绝）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandNodeType {
    Root = 0,
    Literal = 1,
    Argument = 2,
}

impl CommandNodeType {
    fn decode(v: u8) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::Root),
            1 => Ok(Self::Literal),
            2 => Ok(Self::Argument),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// brigadier:string 参数类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StringArgType {
    SingleWord = 0,
    QuotablePhrase = 1,
    GreedyPhrase = 2,
}

impl StringArgType {
    fn decode(v: i32) -> Result<Self, ProtocolError> {
        match v {
            0 => Ok(Self::SingleWord),
            1 => Ok(Self::QuotablePhrase),
            2 => Ok(Self::GreedyPhrase),
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }
}

/// argument parser（白名单内；未知 parser 字符串解码拒绝）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArgParser {
    Bool,
    String(StringArgType),
    Integer { min: Option<i32>, max: Option<i32> },
    Float { min: Option<f32>, max: Option<f32> },
    Double { min: Option<f64>, max: Option<f64> },
    Long { min: Option<i64>, max: Option<i64> },
}

impl ArgParser {
    pub fn id(&self) -> &'static str {
        match self {
            Self::Bool => PARSER_BRIGADIER_BOOL,
            Self::String(_) => PARSER_BRIGADIER_STRING,
            Self::Integer { .. } => PARSER_BRIGADIER_INTEGER,
            Self::Float { .. } => PARSER_BRIGADIER_FLOAT,
            Self::Double { .. } => PARSER_BRIGADIER_DOUBLE,
            Self::Long { .. } => PARSER_BRIGADIER_LONG,
        }
    }

    /// `COMMAND_ARGUMENT_TYPE` 注册表 id（jar `ArgumentTypeInfos.bootstrap` 注册顺序真值）。
    pub fn registry_id(&self) -> i32 {
        match self {
            Self::Bool => 0,
            Self::Float { .. } => 1,
            Self::Double { .. } => 2,
            Self::Integer { .. } => 3,
            Self::Long { .. } => 4,
            Self::String(_) => 5,
        }
    }

    fn encode_props(&self, out: &mut Vec<u8>) {
        match *self {
            Self::Bool => {}
            Self::String(t) => write_varint(t as i32, out),
            Self::Integer { min, max } => {
                let mut flags = 0u8;
                if min.is_some() {
                    flags |= 0x01;
                }
                if max.is_some() {
                    flags |= 0x02;
                }
                out.push(flags);
                if let Some(v) = min {
                    write_i32_be(v, out);
                }
                if let Some(v) = max {
                    write_i32_be(v, out);
                }
            }
            Self::Float { min, max } => {
                let mut flags = 0u8;
                if min.is_some() {
                    flags |= 0x01;
                }
                if max.is_some() {
                    flags |= 0x02;
                }
                out.push(flags);
                if let Some(v) = min {
                    write_f32_be(v, out);
                }
                if let Some(v) = max {
                    write_f32_be(v, out);
                }
            }
            Self::Double { min, max } => {
                let mut flags = 0u8;
                if min.is_some() {
                    flags |= 0x01;
                }
                if max.is_some() {
                    flags |= 0x02;
                }
                out.push(flags);
                if let Some(v) = min {
                    write_f64_be(v, out);
                }
                if let Some(v) = max {
                    write_f64_be(v, out);
                }
            }
            Self::Long { min, max } => {
                let mut flags = 0u8;
                if min.is_some() {
                    flags |= 0x01;
                }
                if max.is_some() {
                    flags |= 0x02;
                }
                out.push(flags);
                if let Some(v) = min {
                    write_i64_be(v, out);
                }
                if let Some(v) = max {
                    write_i64_be(v, out);
                }
            }
        }
    }

    fn decode_props(id: i32, buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        match id {
            0 => Ok((Self::Bool, 0)),
            5 => {
                let (t, n) = read_varint(buf)?;
                Ok((Self::String(StringArgType::decode(t)?), n))
            }
            3 => {
                let (p, n) = Self::decode_integer_props(buf)?;
                Ok((p, n))
            }
            1 => {
                let (p, n) = Self::decode_float_props(buf)?;
                Ok((p, n))
            }
            2 => {
                let (p, n) = Self::decode_double_props(buf)?;
                Ok((p, n))
            }
            4 => {
                let (p, n) = Self::decode_long_props(buf)?;
                Ok((p, n))
            }
            _ => Err(ProtocolError::UnexpectedEof),
        }
    }

    fn decode_integer_props(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[0];
        if flags & !0x03 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut off = 1;
        let min = if flags & 0x01 != 0 {
            let (v, n) = read_i32_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        let max = if flags & 0x02 != 0 {
            let (v, n) = read_i32_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        Ok((Self::Integer { min, max }, off))
    }

    fn decode_float_props(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[0];
        if flags & !0x03 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut off = 1;
        let min = if flags & 0x01 != 0 {
            let (v, n) = read_f32_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        let max = if flags & 0x02 != 0 {
            let (v, n) = read_f32_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        Ok((Self::Float { min, max }, off))
    }

    fn decode_double_props(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[0];
        if flags & !0x03 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut off = 1;
        let min = if flags & 0x01 != 0 {
            let (v, n) = read_f64_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        let max = if flags & 0x02 != 0 {
            let (v, n) = read_f64_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        Ok((Self::Double { min, max }, off))
    }

    fn decode_long_props(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[0];
        if flags & !0x03 != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut off = 1;
        let min = if flags & 0x01 != 0 {
            let (v, n) = read_i64_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        let max = if flags & 0x02 != 0 {
            let (v, n) = read_i64_be(&buf[off..])?;
            off += n;
            Some(v)
        } else {
            None
        };
        Ok((Self::Long { min, max }, off))
    }
}

/// 单个命令节点（flags/children/redirect/name/parser/suggestions 分支全覆盖）。
#[derive(Debug, Clone, PartialEq)]
pub struct CommandNode {
    pub node_type: CommandNodeType,
    pub executable: bool,
    pub children: Vec<i32>,
    pub redirect: Option<i32>,
    pub name: Option<String>,
    pub parser: Option<ArgParser>,
    pub suggestions: Option<String>,
}

impl CommandNode {
    pub fn root(children: Vec<i32>) -> Self {
        Self {
            node_type: CommandNodeType::Root,
            executable: false,
            children,
            redirect: None,
            name: None,
            parser: None,
            suggestions: None,
        }
    }

    pub fn literal(name: &str, executable: bool, children: Vec<i32>) -> Self {
        Self {
            node_type: CommandNodeType::Literal,
            executable,
            children,
            redirect: None,
            name: Some(name.to_string()),
            parser: None,
            suggestions: None,
        }
    }

    pub fn argument(
        name: &str,
        executable: bool,
        children: Vec<i32>,
        parser: ArgParser,
        suggestions: Option<String>,
    ) -> Self {
        Self {
            node_type: CommandNodeType::Argument,
            executable,
            children,
            redirect: None,
            name: Some(name.to_string()),
            parser: Some(parser),
            suggestions,
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        let mut flags = self.node_type as u8;
        if self.executable {
            flags |= 0x04;
        }
        if self.redirect.is_some() {
            flags |= 0x08;
        }
        if self.suggestions.is_some() {
            flags |= 0x10;
        }
        out.push(flags);
        write_varint(self.children.len() as i32, out);
        for c in &self.children {
            write_varint(*c, out);
        }
        if let Some(r) = self.redirect {
            write_varint(r, out);
        }
        if let Some(name) = &self.name {
            encode_string(name, out);
        }
        if let Some(parser) = &self.parser {
            write_varint(parser.registry_id(), out);
            parser.encode_props(out);
        }
        if let Some(s) = &self.suggestions {
            encode_string(s, out);
        }
    }

    fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        if buf.is_empty() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let flags = buf[0];
        if flags & !0x1F != 0 {
            return Err(ProtocolError::UnexpectedEof);
        }
        let node_type = CommandNodeType::decode(flags & 0x03)?;
        let executable = flags & 0x04 != 0;
        let has_redirect = flags & 0x08 != 0;
        let has_suggestions = flags & 0x10 != 0;
        let mut off = 1;
        let (child_count, n) = read_varint(&buf[off..])?;
        off += n;
        if child_count < 0 || child_count as usize > MAX_COMMAND_CHILDREN {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut children = Vec::with_capacity(child_count as usize);
        for _ in 0..child_count {
            let (c, n) = read_varint(&buf[off..])?;
            off += n;
            if c < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            children.push(c);
        }
        let redirect = if has_redirect {
            let (r, n) = read_varint(&buf[off..])?;
            off += n;
            if r < 0 {
                return Err(ProtocolError::UnexpectedEof);
            }
            Some(r)
        } else {
            None
        };
        let name = match node_type {
            CommandNodeType::Root => None,
            CommandNodeType::Literal | CommandNodeType::Argument => {
                let (s, n) = decode_string(&buf[off..])?;
                off += n;
                Some(s)
            }
        };
        let parser = match node_type {
            CommandNodeType::Argument => {
                let (id, n) = read_varint(&buf[off..])?;
                off += n;
                let (p, m) = ArgParser::decode_props(id, &buf[off..])?;
                off += m;
                Some(p)
            }
            _ => None,
        };
        // 类型错配：literal 带 parser 载荷 / argument 缺 parser 在本分支已由形状保证；
        // 但编码侧若 literal 误带 parser（flags 正常、载荷多余）会在上层命令级错位，
        // 这里按“literal/parser 互斥”显式拒绝（调用方构造保证，见单测）。
        let suggestions = if has_suggestions {
            let (s, n) = decode_string(&buf[off..])?;
            off += n;
            Some(s)
        } else {
            None
        };
        Ok((Self { node_type, executable, children, redirect, name, parser, suggestions }, off))
    }
}

/// S2C Commands（0x10）：节点数组 + root 索引。
#[derive(Debug, Clone, PartialEq)]
pub struct Commands {
    pub nodes: Vec<CommandNode>,
    pub root: i32,
}

impl Commands {
    pub fn encode_body(&self, out: &mut Vec<u8>) {
        write_varint(self.nodes.len() as i32, out);
        for n in &self.nodes {
            n.encode_body(out);
        }
        write_varint(self.root, out);
    }

    pub fn decode_body(buf: &[u8]) -> Result<(Self, usize), ProtocolError> {
        let (count, mut off) = read_varint(buf)?;
        if count <= 0 || count as usize > MAX_COMMAND_NODES {
            return Err(ProtocolError::UnexpectedEof);
        }
        let mut nodes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let (n, m) = CommandNode::decode_body(&buf[off..])?;
            off += m;
            // 类型与载荷一致性：root 不带名/parser，literal 不带 parser，argument 必带 parser。
            match n.node_type {
                CommandNodeType::Root => {
                    if n.name.is_some() || n.parser.is_some() {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                }
                CommandNodeType::Literal => {
                    if n.name.is_none() || n.parser.is_some() {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                }
                CommandNodeType::Argument => {
                    if n.name.is_none() || n.parser.is_none() {
                        return Err(ProtocolError::UnexpectedEof);
                    }
                }
            }
            nodes.push(n);
        }
        let (root, n) = read_varint(&buf[off..])?;
        off += n;
        if root < 0 || root as usize >= nodes.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        // 索引越界整包拒绝（防错位整条流）。
        for node in &nodes {
            for c in &node.children {
                if *c as usize >= nodes.len() {
                    return Err(ProtocolError::UnexpectedEof);
                }
            }
            if let Some(r) = node.redirect {
                if r as usize >= nodes.len() {
                    return Err(ProtocolError::UnexpectedEof);
                }
            }
        }
        Ok((Self { nodes, root }, off))
    }
}

/// Commands 打成完整线包（供服务端/测试模拟服务端）。
pub fn encode_commands_packet(v: &Commands, out: &mut Vec<u8>) {
    let mut body = Vec::new();
    v.encode_body(&mut body);
    encode_packet(PLAY_COMMANDS_S2C_ID, &body, out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packets::codec::decode_packet_id;

    #[test]
    fn commands_id_is_0x10_and_matches_generated_table() {
        assert_eq!(PLAY_COMMANDS_S2C_ID, 16);
        assert_eq!(PLAY_COMMANDS_S2C_ID, 0x10);
        assert_eq!(mc_registry::packet_id_in("clientbound.play", "commands"), Some(16));
    }

    #[test]
    fn parser_registry_ids_match_jar_bootstrap_order() {
        assert_eq!(
            (
                ArgParser::Bool.registry_id(),
                ArgParser::Float { min: None, max: None }.registry_id(),
                ArgParser::Double { min: None, max: None }.registry_id(),
                ArgParser::Integer { min: None, max: None }.registry_id(),
                ArgParser::Long { min: None, max: None }.registry_id(),
                ArgParser::String(StringArgType::GreedyPhrase).registry_id(),
            ),
            (0, 1, 2, 3, 4, 5)
        );
        assert_eq!(
            (
                ArgParser::Bool.id(),
                ArgParser::String(StringArgType::SingleWord).id(),
                ArgParser::Integer { min: None, max: None }.id(),
            ),
            (PARSER_BRIGADIER_BOOL, PARSER_BRIGADIER_STRING, PARSER_BRIGADIER_INTEGER)
        );
    }

    #[test]
    fn minimal_root_plus_help_is_byte_exact() {
        // root(children=[1]) + literal "help"(executable)：共 12B。
        // 02 | 00 01 01 | 05 00 04 'h' 'e' 'l' 'p' | 00
        let v = Commands {
            nodes: vec![CommandNode::root(vec![1]), CommandNode::literal("help", true, vec![])],
            root: 0,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        assert_eq!(
            body,
            vec![0x02, 0x00, 0x01, 0x01, 0x05, 0x00, 0x04, b'h', b'e', b'l', b'p', 0x00]
        );
        assert_eq!(body.len(), 12);
        let (got, used) = Commands::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        assert_eq!(got.root, 0);
        assert_eq!(got.nodes.len(), 2);
        // framed 包号 0x10。
        let mut pkt = Vec::new();
        encode_commands_packet(&v, &mut pkt);
        let (_, n) = read_varint(&pkt).unwrap();
        let (id, m) = decode_packet_id(&pkt[n..]).unwrap();
        assert_eq!(id, PLAY_COMMANDS_S2C_ID);
        assert_eq!(Commands::decode_body(&pkt[n + m..]).unwrap().0, v);
    }

    #[test]
    fn argument_parsers_roundtrip() {
        // root -> literal "time"(not executable) -> argument value:integer[0,24000] executable.
        let v = Commands {
            nodes: vec![
                CommandNode::root(vec![1]),
                CommandNode {
                    node_type: CommandNodeType::Literal,
                    executable: false,
                    children: vec![2],
                    redirect: None,
                    name: Some("time".into()),
                    parser: None,
                    suggestions: None,
                },
                CommandNode::argument(
                    "value",
                    true,
                    vec![],
                    ArgParser::Integer { min: Some(0), max: Some(24000) },
                    None,
                ),
            ],
            root: 0,
        };
        let mut body = Vec::new();
        v.encode_body(&mut body);
        let (got, used) = Commands::decode_body(&body).unwrap();
        assert_eq!(used, body.len());
        assert_eq!(got, v);
        // string greedy + suggestions 起步。
        let s = Commands {
            nodes: vec![
                CommandNode::root(vec![1]),
                CommandNode::literal("say", false, vec![2]),
                CommandNode::argument(
                    "message",
                    true,
                    vec![],
                    ArgParser::String(StringArgType::GreedyPhrase),
                    Some(COMMAND_SUGGESTION_ASK_SERVER.into()),
                ),
            ],
            root: 0,
        };
        let mut sb = Vec::new();
        s.encode_body(&mut sb);
        let (got, used) = Commands::decode_body(&sb).unwrap();
        assert_eq!(used, sb.len());
        assert_eq!(got, s);
        assert_eq!(got.nodes[2].suggestions.as_deref(), Some("minecraft:ask_server"));
        // bool 无载荷 + float/double/long 有界 roundtrip。
        for parser in [
            ArgParser::Bool,
            ArgParser::String(StringArgType::SingleWord),
            ArgParser::String(StringArgType::QuotablePhrase),
            ArgParser::Float { min: Some(0.0), max: None },
            ArgParser::Double { min: None, max: Some(1.5) },
            ArgParser::Long { min: Some(-5), max: Some(5) },
            ArgParser::Integer { min: None, max: None },
        ] {
            let c = Commands {
                nodes: vec![
                    CommandNode::root(vec![1]),
                    CommandNode::literal("x", false, vec![2]),
                    CommandNode::argument("a", true, vec![], parser, None),
                ],
                root: 0,
            };
            let mut b = Vec::new();
            c.encode_body(&mut b);
            assert_eq!(Commands::decode_body(&b).unwrap().0, c, "parser {parser:?}");
        }
    }

    #[test]
    fn commands_rejects_unknown_type_parser_limits_and_truncation() {
        let good = Commands {
            nodes: vec![CommandNode::root(vec![1]), CommandNode::literal("help", true, vec![])],
            root: 0,
        };
        let mut body = Vec::new();
        good.encode_body(&mut body);
        // 未知 node type（3）：root flags 0x00 -> 0x03。
        let mut bad_type = body.clone();
        bad_type[1] = 0x03;
        assert!(Commands::decode_body(&bad_type).is_err());
        // 保留 flag 位（0x20）拒绝。
        let mut bad_flag = body.clone();
        bad_flag[1] |= 0x20;
        assert!(Commands::decode_body(&bad_flag).is_err());
        // 未知 parser：把 "help" literal 改成 argument 形（parser id 6 = entity，
        // 注册表真值存在但白名单外，照样整包拒绝）。
        let mut unknown_parser = Vec::new();
        write_varint(2, &mut unknown_parser);
        // root
        unknown_parser.extend_from_slice(&[0x00, 0x01, 0x01]);
        // argument "x" + parser id 6（entity，白名单外）
        unknown_parser.extend_from_slice(&[0x06, 0x00]);
        encode_string("x", &mut unknown_parser);
        write_varint(6, &mut unknown_parser);
        unknown_parser.push(0x00);
        unknown_parser.extend_from_slice(&[0x00]);
        assert!(Commands::decode_body(&unknown_parser).is_err());
        // 未知 string 子类型（3）拒绝。
        let mut bad_string = Vec::new();
        write_varint(2, &mut bad_string);
        bad_string.extend_from_slice(&[0x00, 0x01, 0x01]);
        bad_string.extend_from_slice(&[0x06, 0x00]);
        encode_string("a", &mut bad_string);
        write_varint(5, &mut bad_string);
        write_varint(3, &mut bad_string);
        bad_string.extend_from_slice(&[0x00]);
        assert!(Commands::decode_body(&bad_string).is_err());
        // integer 非法 flags（0x04）拒绝。
        let mut bad_int = Vec::new();
        write_varint(2, &mut bad_int);
        bad_int.extend_from_slice(&[0x00, 0x01, 0x01]);
        bad_int.extend_from_slice(&[0x06, 0x00]);
        encode_string("a", &mut bad_int);
        write_varint(3, &mut bad_int);
        bad_int.push(0x04);
        bad_int.extend_from_slice(&[0x00]);
        assert!(Commands::decode_body(&bad_int).is_err());
        // 空树 / 负数节点数 / 超限节点数拒绝。
        assert!(Commands::decode_body(&[0x00, 0x00]).is_err());
        let mut neg = Vec::new();
        write_varint(-1, &mut neg);
        assert!(Commands::decode_body(&neg).is_err());
        let mut huge = Vec::new();
        write_varint(MAX_COMMAND_NODES as i32 + 1, &mut huge);
        assert!(Commands::decode_body(&huge).is_err());
        // children 超限：root 声称 33 个 children。
        let mut many_children = Vec::new();
        write_varint(1, &mut many_children);
        many_children.push(0x00);
        write_varint(MAX_COMMAND_CHILDREN as i32 + 1, &mut many_children);
        many_children.extend_from_slice(&[0x00]);
        assert!(Commands::decode_body(&many_children).is_err());
        // 索引越界：root children=[9] 但只有 2 节点。
        let mut bad_idx = Vec::new();
        write_varint(2, &mut bad_idx);
        bad_idx.extend_from_slice(&[0x00, 0x01, 0x09]);
        bad_idx.extend_from_slice(&[0x05, 0x00, 0x04, b'h', b'e', b'l', b'p']);
        bad_idx.extend_from_slice(&[0x00]);
        assert!(Commands::decode_body(&bad_idx).is_err());
        // root 越界。
        let mut bad_root = body.clone();
        *bad_root.last_mut().unwrap() = 0x09;
        assert!(Commands::decode_body(&bad_root).is_err());
        // 逐字节截断全部拒绝。
        for cut in 1..body.len() {
            assert!(Commands::decode_body(&body[..cut]).is_err(), "cut {cut}");
        }
        assert!(Commands::decode_body(&[]).is_err());
    }
}
