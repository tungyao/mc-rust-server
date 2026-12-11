//! mc-server lib：只给集成测试（`tests/`）暴露管理面板模块；
//! 二进制入口见 `main.rs`（两边各自编译一份 `admin`，无共享状态）。
pub mod admin;
pub mod admin_advancements; // P116：GET /api/advancements 只读成就进度（与 main.rs 同步声明）
pub mod admin_effects;
pub mod admin_enchant; // P106：/api/enchant 真附魔组件写入（与 main.rs 同步声明）
pub mod admin_redstone; // P101：/api/redstone 只读快照（与 main.rs 同步声明）
pub mod admin_items;
pub mod admin_potion_effects;
pub mod admin_mobs; // P102：与 main.rs 同步声明（两边各自编译一份 admin）
pub mod admin_trades; // P108：与 main.rs 同步声明
pub mod admin_vehicles; // P107：与 main.rs 同步声明（/api/vehicles、/api/vehicle-spawn）
pub mod admin_scoreboard;
pub mod admin_tab;
pub mod admin_tool_durability; // P105：与 main.rs 同步声明
