//! broadcast 扇出层：视距内广播/单播/踢人/全服扇出/聊天节流门/合并限流队列（P54 A3/P78）。

use std::sync::atomic::Ordering;

use mc_core::ChunkPos;

use super::events::{chunk_in_view, chunk_of_pos, unix_millis};
use super::hub::BroadcastHub;
use super::types::QueuedPacket;

impl BroadcastHub {
    /// 事件所在区块视距内的其它连接（快照；调用方再逐个 `unicast` 并维护
    /// `DropState::known`，避免本文件依赖掉落状态）。
    pub fn recipients_in_view(&self, except: u64, chunk: ChunkPos) -> Vec<u64> {
        self.conns
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(id, c)| {
                **id != except && chunk_in_view(chunk_of_pos(c.pos), c.radius, chunk)
            })
            .map(|(id, _)| *id)
            .collect()
    }

    /// 向单个连接排队（对端已注销/队列异常只返回 `false`，调用方跳过）。
    pub fn unicast(&self, conn_id: u64, id: i32, body: Vec<u8>) -> bool {
        let tx = self
            .conns
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conn_id)
            .map(|c| c.tx.clone());
        match tx {
            Some(tx) => tx.try_send(QueuedPacket { id, body }).is_ok(),
            None => false,
        }
    }

    /// P25 踢人：向目标连接排一个踢出信号，其 `play_loop` 在下个节拍（≤50ms）
    /// 看到后主动退出，走与断线完全一致的清理路径。返回 `false` = 已离线。
    pub fn kick(&self, conn_id: u64) -> bool {
        self.unicast(conn_id, super::types::ADMIN_KICK_PACKET_ID, Vec::new())
    }

    /// 向事件所在区块视距内的其它连接各排队一份（`except` 本人不收；`Ack` 不要走这里）。
    ///
    /// P54 A3：默认关——逐包走原 crossbeam 队列，包流逐字节不变；开启后改为
    /// per-conn `VecDeque`，同 tick 内同 chunk 同 section 的 `BlockUpdate` 合并
    /// 为最后一格状态，其它包（尤其 Ack，虽然 Ack 本来就不进 hub）原样排队。
    /// P80 起多格批量改走 `section_blocks_update 0x56`（见 `DropState::broadcast_placed`，
    /// 长树落子按 section 分组：组内 ≥2 格发 1 个 0x56，单格组仍走 0x08）；
    /// 本函数的 throttle 合并只处理 0x08，不碰 0x56（0x56 出厂即批量，无需再合）。
    pub fn broadcast(&self, except: u64, chunk: ChunkPos, id: i32, body: &[u8]) {
        if self.throttle_enabled() {
            let targets: Vec<u64> = {
                let guard = self.conns.read().unwrap_or_else(|p| p.into_inner());
                guard
                    .iter()
                    .filter(|(cid, c)| **cid != except && chunk_in_view(chunk_of_pos(c.pos), c.radius, chunk))
                    .map(|(cid, _)| *cid)
                    .collect()
            };
            for cid in targets {
                self.queue_throttled(cid, QueuedPacket { id, body: body.to_vec() });
            }
            return;
        }
        // 读锁内只拷贝发送端，丢锁后再发送：判定线程永不阻塞，锁粒度最小。
        let targets: Vec<crossbeam_channel::Sender<QueuedPacket>> = {
            let guard = self.conns.read().unwrap_or_else(|p| p.into_inner());
            guard
                .iter()
                .filter(|(cid, c)| **cid != except && chunk_in_view(chunk_of_pos(c.pos), c.radius, chunk))
                .map(|(_, c)| c.tx.clone())
                .collect()
        };
        for tx in targets {
            let _ = tx.try_send(QueuedPacket { id, body: body.to_vec() });
        }
    }

    // --- P78 聊天广播（SystemChat 全服扇出，不按视距过滤） ---

    /// 向除 `except` 外的**所有在线连接**各排一份（`None` = 包括自己在内全发）。
    ///
    /// 聊天/join/quit 公告全服可见，不走视距过滤（与 `broadcast` 的区块视距语义不同）。
    /// 读锁内只拷贝发送端，丢锁后再 `try_send`（判定线程永不阻塞，锁粒度同 `broadcast`）。
    pub fn broadcast_all(&self, except: Option<u64>, id: i32, body: &[u8]) {
        let targets: Vec<crossbeam_channel::Sender<QueuedPacket>> = {
            let guard = self.conns.read().unwrap_or_else(|p| p.into_inner());
            guard
                .iter()
                .filter(|(cid, _)| Some(**cid) != except)
                .map(|(_, c)| c.tx.clone())
                .collect()
        };
        for tx in targets {
            let _ = tx.try_send(QueuedPacket { id, body: body.to_vec() });
        }
    }

    /// P78 聊天节流门（`/api/say` 防刷屏）：距上次成功广播不足
    /// `chat_min_interval_ms` 返回 `false`（调用方回 429）；否则更新时刻并返回 `true`。
    /// 间隔为 0 时恒通过。时钟用 unix millis；多线程竞争下至多多放行一次，不少放行。
    pub fn try_chat_gate(&self) -> bool {
        let min = self.chat_min_interval_ms.load(Ordering::Relaxed);
        if min == 0 {
            return true;
        }
        let now = unix_millis();
        let last = self.chat_last_ms.load(Ordering::Relaxed);
        if now.saturating_sub(last) < min {
            return false;
        }
        self.chat_last_ms.store(now, Ordering::Relaxed);
        true
    }

    /// 两次成功聊天广播的最短间隔（毫秒）；0 = 不限（测试/单机用）。
    pub fn set_chat_min_interval_ms(&self, ms: u64) {
        self.chat_min_interval_ms.store(ms, Ordering::Relaxed);
    }

    pub fn chat_min_interval_ms(&self) -> u64 {
        self.chat_min_interval_ms.load(Ordering::Relaxed)
    }

    /// P97：记一条聊天日志（环形缓冲，超出容量丢最旧；只碰内存短锁）。
    pub fn record_chat_log(&self, sender: &str, text: &str, source: &str) {
        let mut log = self.chat_log.write().unwrap_or_else(|p| p.into_inner());
        log.push_back(super::types::ChatLogEntry {
            ts_ms: unix_millis(),
            sender: sender.to_string(),
            text: text.to_string(),
            source: source.to_string(),
        });
        while log.len() > super::types::DEFAULT_CHAT_LOG_CAPACITY {
            log.pop_front();
        }
    }

    /// P97：聊天日志快照（老→新顺序；admin `/api/chatlog` 用）。
    pub fn chatlog_snapshot(&self) -> Vec<super::types::ChatLogEntry> {
        self.chat_log
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .cloned()
            .collect()
    }
    // --- P54 A3：广播限流（默认关；纯服务端参数） ---

    pub fn throttle_enabled(&self) -> bool {
        self.throttle.load(Ordering::Relaxed)
    }

    pub fn set_throttle(&self, enabled: bool) {
        self.throttle.store(enabled, Ordering::Relaxed);
        if !enabled {
            // 关掉时把残留合并队列放回原通道，避免吞包；顺序保持排队顺序。
            let ids = self.conn_ids();
            for cid in ids {
                for pkt in self.drain_throttled(cid) {
                    let _ = self.unicast(cid, pkt.id, pkt.body);
                }
            }
        }
    }

    pub fn max_queue(&self) -> usize {
        self.max_queue.load(Ordering::Relaxed)
    }

    /// 合并队列上限（0 视为 1）。设置后不会丢已排队的包。
    pub fn set_max_queue(&self, n: usize) {
        self.max_queue.store(n.max(1), Ordering::Relaxed);
    }

    pub fn throttle_stats(&self) -> (u64, u64, u64) {
        (
            self.queued.load(Ordering::Relaxed),
            self.dropped.load(Ordering::Relaxed),
            self.merged_blocks.load(Ordering::Relaxed),
        )
    }

    /// 给单个接收连接排一个（可能合并的）包；只处理 `BlockUpdate`。
    fn queue_throttled(&self, conn_id: u64, pkt: QueuedPacket) {
        let key = if pkt.id == mc_protocol::packets::PLAY_BLOCK_UPDATE_S2C_ID {
            mc_protocol::packets::BlockUpdate::decode_body(&pkt.body).ok().map(|(u, _)| {
                (
                    mc_world::chunk_of_block(u.x, u.z).0,
                    mc_world::chunk_of_block(u.x, u.z).1,
                    ((u.y - mc_world::MIN_Y) / 16) as i16,
                    u.x, u.y, u.z,
                )
            })
        } else {
            None
        };
        // 单把读锁只用于定位连接；发包/排空绝不持它（计划 §6.2）。
        let guard = self.conns.read().unwrap_or_else(|p| p.into_inner());
        let Some(conn) = guard.get(&conn_id) else { return };
        let mut q = conn.pending.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(key) = key {
            if let Some(&idx) = q.index.get(&key) {
                // 同 section 同格只保留最后一次状态；不新增队列项。
                if let Some(slot) = q.queue.get_mut(idx) {
                    *slot = pkt;
                }
                self.merged_blocks.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
        if q.queue.len() >= self.max_queue() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let next_index = q.queue.len();
        if let Some(key) = key {
            q.index.insert(key, next_index);
        }
        q.queue.push_back(pkt);
        self.queued.fetch_add(1, Ordering::Relaxed);
    }

    /// 由 `play_loop` 的 50ms 节拍排空合并队列（视距 flush 已先于本函数调用）。
    pub fn drain_throttled(&self, conn_id: u64) -> Vec<QueuedPacket> {
        let guard = self.conns.read().unwrap_or_else(|p| p.into_inner());
        let Some(conn) = guard.get(&conn_id) else { return Vec::new() };
        let mut q = conn.pending.lock().unwrap_or_else(|p| p.into_inner());
        let out: Vec<QueuedPacket> = q.queue.drain(..).collect();
        q.index.clear();
        drop(q);
        drop(guard);
        if !out.is_empty() {
            self.queued.fetch_sub(out.len() as u64, Ordering::Relaxed);
        }
        out
    }
}
