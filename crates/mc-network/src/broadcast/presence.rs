//! broadcast 在场层：玩家实体互见登记/快照/per-viewer known 集（P43）与挖掘动画目标（P84）。

use super::hub::BroadcastHub;
use super::types::PlayerEntityState;

impl BroadcastHub {
    // -----------------------------------------------------------------------
    // P43 玩家实体互见：登记/快照/per-viewer known 集。
    // -----------------------------------------------------------------------

    /// 登记一个连接的对外玩家实体（Join 完成后、视距区块已下发时调用）。
    pub fn enable_player(&self, conn_id: u64, state: PlayerEntityState) {
        self.players.write().unwrap_or_else(|p| p.into_inner()).insert(conn_id, state);
        self.player_known.write().unwrap_or_else(|p| p.into_inner()).entry(conn_id).or_default();
    }

    pub fn player_state(&self, conn_id: u64) -> Option<PlayerEntityState> {
        self.players.read().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()
    }

    /// 全部在线玩家快照（视者同步用；读锁内只做 Copy 集合，丢锁后再发包）。
    pub fn player_states(&self) -> Vec<(u64, PlayerEntityState)> {
        self.players.read().unwrap_or_else(|p| p.into_inner()).iter().map(|(&id, &s)| (id, s)).collect()
    }

    /// 移动包后更新本连接的对外玩家姿态（不改视距条目，避免死锁）。
    pub fn update_player_pose(&self, conn_id: u64, pos: (f64, f64, f64), yaw: f32, pitch: f32) {
        if let Some(s) = self.players.write().unwrap_or_else(|p| p.into_inner()).get_mut(&conn_id) {
            s.pos = pos;
            s.yaw = yaw;
            s.pitch = pitch;
        }
    }

    pub fn is_player_known(&self, viewer: u64, entity_id: i32) -> bool {
        self.player_known.read().unwrap_or_else(|p| p.into_inner())
            .get(&viewer).map(|s| s.contains(&entity_id)).unwrap_or(false)
    }

    /// 首次发给该视者时返回 `true`（去重：重复 Join/同 tick 补发只发一次 Spawn）。
    pub fn mark_player_known(&self, viewer: u64, entity_id: i32) -> bool {
        self.player_known.write().unwrap_or_else(|p| p.into_inner())
            .entry(viewer).or_default().insert(entity_id)
    }

    pub fn unmark_player_known(&self, viewer: u64, entity_id: i32) {
        if let Some(ids) = self.player_known.write().unwrap_or_else(|p| p.into_inner()).get_mut(&viewer) {
            ids.remove(&entity_id);
        }
    }

    pub fn player_known_ids(&self, viewer: u64) -> Vec<i32> {
        self.player_known.read().unwrap_or_else(|p| p.into_inner())
            .get(&viewer).map(|s| s.iter().copied().collect()).unwrap_or_default()
    }

    // -----------------------------------------------------------------------
    // P84 挖掘动画目标跟踪：每连接最多一个进行中目标（START 登记）。
    // -----------------------------------------------------------------------

    /// 登记本连接的进行中挖掘目标（合法 START 时调用；换目标由调用方先取消旧格）。
    pub fn set_dig_target(&self, conn_id: u64, x: i32, y: i32, z: i32) {
        self.dig_targets.write().unwrap_or_else(|p| p.into_inner()).insert(conn_id, (x, y, z));
    }

    /// 本连接记住的挖掘目标（无则 `None`）。
    pub fn dig_target(&self, conn_id: u64) -> Option<(i32, i32, i32)> {
        self.dig_targets.read().unwrap_or_else(|p| p.into_inner()).get(&conn_id).copied()
    }

    /// 取走并返回本连接记住的挖掘目标（取消路径用；无则 `None`）。
    pub fn take_dig_target(&self, conn_id: u64) -> Option<(i32, i32, i32)> {
        self.dig_targets.write().unwrap_or_else(|p| p.into_inner()).remove(&conn_id)
    }

    /// 取走本连接的挖掘目标并给视距内其它连接发 stage 255 取消
    /// （ABORT 松开 / STOP 完成 / 换目标旧格 / 断线时清裂纹；entity 用本连接
    /// 对外 id，无登记时回退 `PLAYER_ENTITY_ID`，与 `queue_destroy_stage` 同口径）。
    /// 成功取消返回 `true`；无记住目标时无操作返回 `false`。
    pub fn cancel_dig_overlay(&self, conn_id: u64) -> bool {
        let Some((x, y, z)) = self.take_dig_target(conn_id) else { return false };
        let entity_id = self
            .player_state(conn_id)
            .map(|s| s.entity_id)
            .unwrap_or(crate::drop_state::PLAYER_ENTITY_ID);
        let mut body = Vec::new();
        mc_protocol::packets::BlockDestruction {
            entity_id,
            x,
            y,
            z,
            stage: mc_protocol::packets::DESTROY_STAGE_CANCEL,
        }
        .encode_body(&mut body);
        self.broadcast(
            conn_id,
            mc_world::chunk_of_block(x, z),
            mc_protocol::packets::PLAY_BLOCK_DESTRUCTION_S2C_ID,
            &body,
        );
        true
    }
}
