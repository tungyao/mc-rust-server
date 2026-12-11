//! packets: 26.3/777 包定义，按阶段拆分，每文件<=200行
//! - codec: 基础编解码 + 组帧
//! - handshake/status/login/config: 各阶段包
//! - play_*: Play包（ID已按P4A对照表核对777）
//! 兼容：`packets::X` 路径不变（全部 pub use 重导出）。
mod block_tags_777;
pub mod codec;
pub mod config;
pub mod handshake;
pub mod login;
pub mod vanilla_config_777;
// nbt.rs 在 src/ 顶层（Registry/区块多处共用，不专属于 packets 阶段）；
// 这里用 #[path] 接进来，保持 `packets::nbt` / `packets::NbtTag` 路径不变。
#[path = "../nbt.rs"]
pub mod nbt;
pub mod play_abilities;
pub mod play_advancements;
pub mod play_block;
pub mod play_block_entity; // P115：BlockEntityData 0x06（双源见文件头）
pub mod play_combat; // P109：HurtAnimation 0x2B / DamageEvent 0x19（双源见文件头）
pub mod play_chat;
pub mod play_chunk;
pub mod play_command_execute;
pub mod play_commands;
pub mod play_components;
pub mod play_creative_slot; // P104：C2S 创造槽 0x39（Short + delimited Slot，双源见文件头）
pub mod play_effects;
pub mod play_explode; // P110：Explode 0x24（双源布局，见文件头）
pub mod play_entity;
pub mod play_equipment;
pub mod play_info;
pub mod play_login;
pub mod play_mob_effect;
pub mod play_player_chat;
pub mod play_mob; // P102：生物 Spawn/元数据 + C2S Attack/Interact（双源见文件头）
pub mod play_merchant; // P108：Merchant Offers 0x35 / Select Trade 0x34（三源见文件头）
pub mod play_recipe_book;
pub mod play_scoreboard;
pub mod play_sync;
pub mod play_tab;
pub mod play_update_recipes;
pub mod play_vehicle; // P107：载具 SetPassengers/MoveVehicle + C2S MoveVehicle/PaddleBoat（双源见文件头）
pub mod status;

// ---------------------------------------------------------------------------
// 编译期 ID 查表（P2-A 做法，与 mc-world 的 registry_id 一致）：
// mc_registry::packet_id / entity_id 内部用 format! 做短名补全，不是 const fn；
// 这里直接在 build.rs 从 data/777/*.json 生成的静态表上做等价的 const 线性查找，
// 使包 ID / 实体类型 ID 既是编译期常量，又随数据 codegen 自动漂移。
// 名称缺失时编译期 panic，不允许静默回退到硬编码值。
// ---------------------------------------------------------------------------

/// 字节级 const 字符串比较（`str == str` 依赖的 `PartialEq` 不是 const fn）。
const fn str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// `mc_registry::packet_id_in(state, name)` 的 const 版本。
/// `state` 形如 `"clientbound.play"` / `"serverbound.login"`。
pub(crate) const fn packet_id(state: &str, name: &str) -> i32 {
    let table = mc_registry::PACKETS;
    let mut i = 0;
    while i < table.len() {
        let (s, n, id) = table[i];
        if str_eq(s, state) && str_eq(n, name) {
            return id;
        }
        i += 1;
    }
    panic!("mc-registry generated PACKETS table is missing a required packet");
}

/// `mc_registry::entity_id(name)` 的 const 版本（此处只使用 `minecraft:` 全名）。
pub(crate) const fn entity_id(name: &str) -> i32 {
    let table = mc_registry::ENTITIES;
    let mut i = 0;
    while i < table.len() {
        let (id, n) = table[i];
        if str_eq(n, name) {
            return id as i32;
        }
        i += 1;
    }
    panic!("mc-registry generated ENTITIES table is missing a required entity");
}

pub use codec::*;
pub use config::*;
pub use handshake::*;
pub use login::*;
pub use nbt::*;
pub use play_abilities::*;
pub use play_advancements::*;
pub use play_block::*;
pub use play_block_entity::*;
pub use play_combat::*;
pub use play_chat::*;
pub use play_chunk::*;
pub use play_command_execute::*;
pub use play_commands::*;
pub use play_components::*;
pub use play_creative_slot::*;
pub use play_effects::*;
pub use play_explode::*;
pub use play_entity::*;
pub use play_equipment::*;
pub use play_info::*;
pub use play_login::*;
pub use play_mob_effect::*;
pub use play_merchant::*;
pub use play_player_chat::*;
pub use play_mob::*;
pub use play_recipe_book::*;
pub use play_scoreboard::*;
pub use play_sync::*;
pub use play_tab::*;
pub use play_update_recipes::*;
pub use play_vehicle::*;
pub use status::*;

#[cfg(test)]
mod registry_id_tests {
    /// 所有包 ID 常量必须与 `mc-registry` 由 data/777/packets.json 生成的表一致（防漂移）。
    #[test]
    fn packet_id_constants_match_generated_table() {
        let cases: &[(i32, &str, &str)] = &[
            (
                super::HANDSHAKE_PACKET_ID,
                "serverbound.handshake",
                "intention",
            ),
            (super::LOGIN_START_PACKET_ID, "serverbound.login", "hello"),
            (
                super::LOGIN_SUCCESS_PACKET_ID,
                "clientbound.login",
                "login_finished",
            ),
            (
                super::LOGIN_ACKNOWLEDGED_PACKET_ID,
                "serverbound.login",
                "login_acknowledged",
            ),
            (
                super::SET_COMPRESSION_PACKET_ID,
                "clientbound.login",
                "login_compression",
            ),
            (
                super::ENCRYPTION_REQUEST_PACKET_ID,
                "clientbound.login",
                "hello",
            ),
            (
                super::ENCRYPTION_RESPONSE_PACKET_ID,
                "serverbound.login",
                "key",
            ),
            (
                super::STATUS_REQUEST_PACKET_ID,
                "serverbound.status",
                "status_request",
            ),
            (
                super::STATUS_RESPONSE_PACKET_ID,
                "clientbound.status",
                "status_response",
            ),
            (super::PING_PACKET_ID, "serverbound.status", "ping_request"),
            (super::PONG_PACKET_ID, "clientbound.status", "pong_response"),
            (
                super::CONFIG_FINISH_S2C_ID,
                "clientbound.config",
                "finish_configuration",
            ),
            (
                super::CONFIG_FINISH_ACK_C2S_ID,
                "serverbound.config",
                "finish_configuration",
            ),
            (
                super::CONFIG_REGISTRY_DATA_S2C_ID,
                "clientbound.config",
                "registry_data",
            ),
            (
                super::CONFIG_KNOWN_PACKS_S2C_ID,
                "clientbound.config",
                "select_known_packs",
            ),
            (
                super::CONFIG_KNOWN_PACKS_C2S_ID,
                "serverbound.config",
                "select_known_packs",
            ),
            (
                super::CONFIG_UPDATE_TAGS_S2C_ID,
                "clientbound.config",
                "update_tags",
            ),
            (
                super::PLAY_PLAYER_ACTION_C2S_ID,
                "serverbound.play",
                "player_action",
            ),
            (
                super::PLAY_USE_ITEM_ON_C2S_ID,
                "serverbound.play",
                "use_item_on",
            ),
            (super::PLAY_USE_ITEM_C2S_ID, "serverbound.play", "use_item"),
            (super::PLAY_PUNCH_C2S_ID, "serverbound.play", "punch"),
            (
                super::PLAY_CLICK_CONTAINER_C2S_ID,
                "serverbound.play",
                "container_click",
            ),
            (
                super::PLAY_SET_HELD_ITEM_C2S_ID,
                "serverbound.play",
                "set_carried_item",
            ),
            (
                super::PLAY_SET_CREATIVE_SLOT_C2S_ID,
                "serverbound.play",
                "set_creative_mode_slot",
            ),
            (
                super::PLAY_BLOCK_UPDATE_S2C_ID,
                "clientbound.play",
                "block_update",
            ),
            (
                super::PLAY_BLOCK_CHANGED_ACK_S2C_ID,
                "clientbound.play",
                "block_changed_ack",
            ),
            (
                super::PLAY_SECTION_BLOCKS_UPDATE_S2C_ID,
                "clientbound.play",
                "section_blocks_update",
            ),
            (
                super::PLAY_SET_CENTER_CHUNK_ID,
                "clientbound.play",
                "set_chunk_cache_center",
            ),
            (
                super::PLAY_CHUNK_DATA_ID,
                "clientbound.play",
                "level_chunk_with_light",
            ),
            (
                super::PLAY_UNLOAD_CHUNK_ID,
                "clientbound.play",
                "forget_level_chunk",
            ),
            (
                super::PLAY_CHUNK_BATCH_START_ID,
                "clientbound.play",
                "chunk_batch_start",
            ),
            (
                super::PLAY_CHUNK_BATCH_FINISHED_ID,
                "clientbound.play",
                "chunk_batch_finished",
            ),
            (super::PLAY_GAME_EVENT_ID, "clientbound.play", "game_event"),
            (super::PLAY_SPAWN_ENTITY_S2C_ID, "clientbound.play", "add_entity"),
            (super::PLAY_SET_ENTITY_DATA_S2C_ID, "clientbound.play", "set_entity_data"),
            (super::PLAY_REMOVE_ENTITIES_S2C_ID, "clientbound.play", "remove_entities"),
            (super::PLAY_ENTITY_POSITION_SYNC_S2C_ID, "clientbound.play", "entity_position_sync"),
            (super::PLAY_UPDATE_ENTITY_POS_S2C_ID, "clientbound.play", "move_entity_pos"),
            (super::PLAY_PICKUP_ITEM_S2C_ID, "clientbound.play", "take_item_entity"),
            (super::PLAY_BLOCK_ENTITY_DATA_S2C_ID, "clientbound.play", "block_entity_data"),
            (super::PLAY_SET_CONTAINER_CONTENT_S2C_ID, "clientbound.play", "container_set_content"),
            (super::PLAY_SET_CONTAINER_SLOT_S2C_ID, "clientbound.play", "container_set_slot"),
            (super::PLAY_SYSTEM_CHAT_S2C_ID, "clientbound.play", "system_chat"),
            (super::PLAY_CHAT_C2S_ID, "serverbound.play", "chat"),
            (super::PLAY_PLAYER_CHAT_S2C_ID, "clientbound.play", "player_chat"),
            (super::PLAY_DISGUISED_CHAT_S2C_ID, "clientbound.play", "disguised_chat"),
            (super::PLAY_TAB_LIST_S2C_ID, "clientbound.play", "tab_list"),
            (super::PLAY_SET_PLAYER_TEAM_S2C_ID, "clientbound.play", "set_player_team"),
            (super::PLAY_PLAYER_INFO_UPDATE_S2C_ID, "clientbound.play", "player_info_update"),
            (super::PLAY_PLAYER_INFO_REMOVE_S2C_ID, "clientbound.play", "player_info_remove"),
            (super::PLAY_PLAYER_ABILITIES_S2C_ID, "clientbound.play", "player_abilities"),
            (super::PLAY_RECIPE_BOOK_ADD_S2C_ID, "clientbound.play", "recipe_book_add"),
            (super::PLAY_RECIPE_BOOK_REMOVE_S2C_ID, "clientbound.play", "recipe_book_remove"),
            (super::PLAY_RECIPE_BOOK_SETTINGS_S2C_ID, "clientbound.play", "recipe_book_settings"),
            (super::PLAY_UPDATE_RECIPES_S2C_ID, "clientbound.play", "update_recipes"),
            (super::PLAY_PLACE_RECIPE_C2S_ID, "serverbound.play", "place_recipe"),
            (super::PLAY_PLACE_GHOST_RECIPE_S2C_ID, "clientbound.play", "place_ghost_recipe"),
            (super::PLAY_SET_OBJECTIVE_S2C_ID, "clientbound.play", "set_objective"),
            (super::PLAY_SET_SCORE_S2C_ID, "clientbound.play", "set_score"),
            (super::PLAY_SET_DISPLAY_OBJECTIVE_S2C_ID, "clientbound.play", "set_display_objective"),
            (super::PLAY_AWARD_STATS_S2C_ID, "clientbound.play", "award_stats"),
            (super::PLAY_RESET_SCORE_S2C_ID, "clientbound.play", "reset_score"),
            (super::PLAY_COMMANDS_S2C_ID, "clientbound.play", "commands"),
            (super::PLAY_CHAT_COMMAND_C2S_ID, "serverbound.play", "chat_command"),
            (super::PLAY_COMMAND_SUGGESTION_C2S_ID, "serverbound.play", "command_suggestion"),
            (super::PLAY_COMMAND_SUGGESTIONS_S2C_ID, "clientbound.play", "command_suggestions"),
            (super::PLAY_SOUND_EFFECT_S2C_ID, "clientbound.play", "sound"),
            (super::PLAY_LEVEL_EVENT_S2C_ID, "clientbound.play", "level_event"),
            (super::PLAY_LEVEL_PARTICLES_S2C_ID, "clientbound.play", "level_particles"),
            (super::PLAY_EXPLODE_S2C_ID, "clientbound.play", "explode"),
            (super::PLAY_SET_EQUIPMENT_S2C_ID, "clientbound.play", "set_equipment"),
            (super::PLAY_UPDATE_MOB_EFFECT_S2C_ID, "clientbound.play", "update_mob_effect"),
            (super::PLAY_REMOVE_MOB_EFFECT_S2C_ID, "clientbound.play", "remove_mob_effect"),
            (super::PLAY_LOGIN_PLAY_ID, "clientbound.play", "login"),
            (super::PLAY_PLAYER_POSITION_SYNC_ID, "clientbound.play", "player_position"),
            (super::PLAY_KEEPALIVE_S2C_ID, "clientbound.play", "keep_alive"),
            (super::PLAY_KEEPALIVE_C2S_ID, "serverbound.play", "keep_alive"),
            (super::PLAY_MOVE_POS_C2S_ID, "serverbound.play", "move_player_pos"),
            (super::PLAY_MOVE_POSROT_C2S_ID, "serverbound.play", "move_player_pos_rot"),
            (super::PLAY_MOVE_ROT_C2S_ID, "serverbound.play", "move_player_rot"),
            (super::PLAY_MOVE_FLAGS_C2S_ID, "serverbound.play", "move_player_status_only"),
            (super::PLAY_SET_HEALTH_S2C_ID, "clientbound.play", "set_health"),
            (super::PLAY_HURT_ANIMATION_S2C_ID, "clientbound.play", "hurt_animation"),
            (super::PLAY_DAMAGE_EVENT_S2C_ID, "clientbound.play", "damage_event"),
            (super::PLAY_UPDATE_ADVANCEMENTS_S2C_ID, "clientbound.play", "update_advancements"),
            (super::PLAY_MERCHANT_OFFERS_S2C_ID, "clientbound.play", "merchant_offers"),
            (super::PLAY_SELECT_TRADE_C2S_ID, "serverbound.play", "select_trade"),
            (super::PLAY_SET_PASSENGERS_S2C_ID, "clientbound.play", "set_passengers"),
            (super::PLAY_MOVE_VEHICLE_S2C_ID, "clientbound.play", "move_vehicle"),
            (super::PLAY_MOVE_VEHICLE_C2S_ID, "serverbound.play", "move_vehicle"),
            (super::PLAY_PADDLE_BOAT_C2S_ID, "serverbound.play", "paddle_boat"),
        ];
        for &(constant, state, name) in cases {
            assert_eq!(
                mc_registry::packet_id_in(state, name),
                Some(constant),
                "packet ID drift: {state}/{name}"
            );
        }
    }

    #[test]
    fn entity_position_sync_id_is_0x23() {
        assert_eq!(super::PLAY_ENTITY_POSITION_SYNC_S2C_ID, 0x23);
    }

    #[test]
    fn item_entity_type_id_matches_generated_table() {
        assert_eq!(super::ITEM_ENTITY_TYPE_ID, 72);
        assert_eq!(
            mc_registry::entity_id("minecraft:item"),
            Some(super::ITEM_ENTITY_TYPE_ID as u32)
        );
    }
}
