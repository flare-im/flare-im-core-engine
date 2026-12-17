//! 补拉回来的消息：断线期间到的没人提醒过，在后台、本进程出系统通知、提醒不归推送时补一次。

use super::*;

impl NotifyCenter {
    /// 补拉回来的一批里可能要提示的那些（同步不阻塞）。只在后台、本进程出系统通知、而提醒不归推送
    /// 时才有：断线期间到的消息没人提醒过。
    pub(crate) fn catch_up_candidates(
        &self,
        messages: &[IMMessage],
        user_id: &str,
    ) -> Vec<IMMessage> {
        if !self.reach.catch_up_alerts() {
            return Vec::new();
        }
        messages
            .iter()
            .filter(|message| alertable(message, user_id))
            .cloned()
            .collect()
    }

    /// 补拉回来的消息：仍未读、台账里没有的，走同一个决策、同一道闸门。同一会话合成一条带条数的
    /// 通知；整批同一个时刻，设备最小响铃间隔挡住第二声，所以最多响一次。前台不补。
    pub(crate) async fn present_catch_up(&self, candidates: Vec<IMMessage>, user_id: &str) {
        if candidates.is_empty() || self.ended() || !self.reach.catch_up_alerts() {
            return;
        }
        let now = self.clock.now_ms() as i64;
        let summaries = self.summaries(&candidates).await;
        let fresh: Vec<IMMessage> = candidates
            .into_iter()
            .filter(|message| {
                let unread = summaries
                    .get(&message.conversation_id)
                    .is_none_or(|summary| message.conversation_seq > summary.last_read_seq);
                let alerted = self
                    .alerts
                    .collapse_id(&scope_of(message))
                    .is_some_and(|key| self.alerts.covers(&key, message.conversation_seq.max(1)));
                unread && !alerted
            })
            .collect();
        let (admitted, _) = self
            .decide_candidates(AlertSurface::System, fresh, &summaries, user_id, now)
            .await;
        if admitted.is_empty() {
            return;
        }
        let (orders, tails) = {
            let mut state = self.lock_state();
            if state.user_id != user_id {
                state.user_id = user_id.to_owned();
            }
            self.admit_catch_up(&mut state, admitted, now)
        };
        for (conversation_id, due_ms) in tails {
            self.schedule_tail(conversation_id, due_ms);
        }
        self.host.load().note_catch_up_alerts(orders.len());
        self.present(orders, &summaries, user_id).await;
    }

    /// 补拉的候选按会话归拢后逐条过闸门（阶梯、预算、摘要照算），一个会话只出一条：最新一条、
    /// 闸门的条数，这一组里响过就响。整组都被吞并的照实时的做法留给尾部刷新。
    fn admit_catch_up(
        &self,
        state: &mut CenterState,
        admitted: Vec<Candidate>,
        now: i64,
    ) -> (Vec<Order>, Vec<(String, i64)>) {
        let mut grouped: Vec<(String, Vec<Candidate>)> = Vec::new();
        for candidate in admitted {
            let scope = scope_of(&candidate.message);
            match grouped.iter_mut().find(|(id, _)| *id == scope) {
                Some((_, group)) => group.push(candidate),
                None => grouped.push((scope, vec![candidate])),
            }
        }
        let CenterState { device, slots, .. } = state;
        let mut orders = Vec::new();
        let mut tails = Vec::new();
        for (conversation_id, group) in grouped {
            // 这一组发出去了没有、响没响、闸门给的条数。
            let mut sent: Option<bool> = None;
            let mut count = 0;
            let mut latest = None;
            for candidate in group {
                let Some(slot) = self.slot(slots, &conversation_id, candidate.kind, now) else {
                    continue;
                };
                slot.max_seq = slot.max_seq.max(candidate.message.conversation_seq);
                let input = GateInput {
                    kind: slot.kind,
                    tier: candidate.tier,
                    tag: slot.tag,
                };
                let admitted = self.gate.admit(now, input, &mut slot.gate, device);
                count = match admitted.slot {
                    SlotAction::Loud { count } => {
                        sent = Some(true);
                        count
                    }
                    SlotAction::Quiet { count } => {
                        sent = Some(sent.unwrap_or(false));
                        count
                    }
                    SlotAction::Defer { due_ms, count } => {
                        slot.tail_due_ms = Some(due_ms);
                        tails.push((conversation_id.clone(), due_ms));
                        count
                    }
                    SlotAction::CountOnly { count } => count,
                };
                if let Some(digest) = admitted.digest {
                    orders.push(Order::Digest {
                        conversations: u32::from(digest.conversations),
                        messages: digest.messages,
                    });
                }
                latest = Some(candidate);
            }
            let (Some(candidate), Some(slot)) = (latest, slots.get_mut(&conversation_id)) else {
                continue;
            };
            match sent {
                // 这条已经带上最新一条与条数，到期的尾部刷新没有可补的。
                Some(loud) => {
                    slot.latest = None;
                    orders.push(Order::Message {
                        collapse_id: slot.collapse_id.clone(),
                        count,
                        loud,
                        candidate: Box::new(candidate),
                        surface: AlertSurface::System,
                        replace: false,
                    });
                }
                None => slot.latest = Some(Box::new(candidate)),
            }
        }
        (orders, tails)
    }
}
