use super::*;

impl NotifyCenter {
    // ---------------------------------------------------------------------------------------
    // 实时到达的消息
    // ---------------------------------------------------------------------------------------

    /// 一批实时到达的消息里可能要提示的那些（同步不阻塞，供时间线先拿走消息）。此刻提示归推送时
    /// 一条不剩。正在看的聚焦会话里的不提示，记进台账（有意不响）。
    pub(crate) fn live_candidates(&self, messages: &[IMMessage], user_id: &str) -> Vec<IMMessage> {
        if !self.reach.presents_locally() {
            return Vec::new();
        }
        let host = self.host.load();
        let foreground = self.reach.is_foreground();
        let (candidates, silenced): (Vec<&IMMessage>, Vec<&IMMessage>) = messages
            .iter()
            .filter(|message| alertable(message, user_id))
            .partition(|message| !foreground || !host.is_focused(&message.conversation_id));
        self.alerts.note_silenced(&positions(silenced));
        candidates.into_iter().cloned().collect()
    }

    /// 决策、过闸门、出文案、交给宿主。在送达确认之前做完：确认即承诺由本进程提示。
    /// 提示了的在出文案时已记进台账；其余的是有意不响（免打扰、勿扰、闸门压住），
    /// 做完之后一并记下。此刻提示归推送时什么都不做、不记。
    pub(crate) async fn present_live(&self, candidates: Vec<IMMessage>, user_id: &str) {
        if candidates.is_empty() || self.ended() {
            return;
        }
        if !self.reach.presents_locally() {
            return;
        }
        let mut handled = positions(&candidates);
        let held = self.admit_live(candidates, user_id).await;
        // 推迟的到期时再记：那时提示了的由出文案记下，没提示的记成有意不响。
        handled.retain(|position| !held.contains(position));
        // 做决策期间提示转给了推送（切到后台、托管）：不确认，也就不记，推送照常提示。
        // shortcut: 这里记了之后、确认再判之前切走，或 `live_candidates` 记下之后切走，有意不响的那几条
        // 推送副本也不响（用户刚刚还在前台）；要消除就得把记账挪到确认那一刻。
        if self.reach.presents_locally() {
            self.alerts.note_silenced(&handled);
        }
    }

    /// 返回按多端策略推迟了的那些（会话、seq），它们到期再判（[`Self::on_hold_due`]）。
    async fn admit_live(&self, candidates: Vec<IMMessage>, user_id: &str) -> Vec<(String, u64)> {
        let now = self.clock.now_ms() as i64;
        let summaries = self.summaries(&candidates).await;
        let (admitted, held_positions) = self
            .decide_candidates(candidates, &summaries, user_id, now)
            .await;
        self.admit_decided(admitted, &summaries, user_id, now).await;
        held_positions
    }

    /// 逐条决策：不提示的丢掉，按多端策略推迟的排到期再判，返回要提示的与推迟了的位置。
    pub(super) async fn decide_candidates(
        &self,
        candidates: Vec<IMMessage>,
        summaries: &HashMap<String, Conversation>,
        user_id: &str,
        now: i64,
    ) -> (Vec<Candidate>, Vec<(String, u64)>) {
        let settings = match self.cached_settings() {
            Some(value) => Some(value),
            None => self.restore_settings().await,
        };
        let user = user_prefs(settings.as_ref());
        let local_time = Some(local_minute_of_week(now));
        let other_device_attentive = self.reach.other_device_attentive();

        let mut admitted = Vec::with_capacity(candidates.len());
        let mut held = Vec::new();
        let mut hold_ms = 0;
        for message in candidates {
            let summary = summaries.get(&message.conversation_id);
            let class = alert_class(&message);
            let mention = mentioned(&message, user_id);
            let decision = decide(&DecideInput {
                class,
                mentioned: mention,
                from_self: false,
                conversation: summary.map(conversation_prefs).unwrap_or_default(),
                user,
                local_time,
                other_device_attentive,
            });
            // 不提示、只更新角标（角标另算）的到这里为止。
            let Some(tier) = decision.tier() else {
                continue;
            };
            let kind = conversation_kind(conversation_type_of(summary, &message));
            let candidate = Candidate {
                message,
                tier,
                mentioned: mention == Mentioned::Yes,
                urgent: class == AlertClass::Urgent,
                kind,
            };
            match decision {
                Decision::Delay { delay_ms, .. } => {
                    hold_ms = hold_ms.max(delay_ms);
                    held.push(candidate);
                }
                _ => admitted.push(candidate),
            }
        }
        let held_positions = positions(held.iter().map(|candidate| &candidate.message));
        if !held.is_empty() {
            self.schedule_hold(held, now.saturating_add(hold_ms), user_id.to_owned());
        }
        (admitted, held_positions)
    }

    /// 决策过的候选：统一过闸门，出文案交给宿主。
    async fn admit_decided(
        &self,
        admitted: Vec<Candidate>,
        summaries: &HashMap<String, Conversation>,
        user_id: &str,
        now: i64,
    ) {
        if admitted.is_empty() {
            return;
        }
        let (orders, tails) = {
            let mut state = self.lock_state();
            if state.user_id != user_id {
                state.user_id = user_id.to_owned();
            }
            self.admit_system(&mut state, admitted, now)
        };
        for (conversation_id, due_ms) in tails {
            self.schedule_tail(conversation_id, due_ms);
        }
        self.present(orders, summaries, user_id).await;
    }

    /// 逐条过闸门。立即发的出文案；吞并的记下最新一条，到间隔结束补一次尾部刷新。
    fn admit_system(
        &self,
        state: &mut CenterState,
        admitted: Vec<Candidate>,
        now: i64,
    ) -> (Vec<Order>, Vec<(String, i64)>) {
        let CenterState { device, slots, .. } = state;
        let mut orders = Vec::new();
        let mut tails = Vec::new();
        for candidate in admitted {
            let conversation_id = scope_of(&candidate.message);
            let Some(slot) = self.slot(slots, &conversation_id, candidate.kind, now) else {
                continue;
            };
            // 推送或台账已覆盖的消息不消耗闸门预算、也不提前打开槽位节流窗口。
            if self
                .alerts
                .covers(&slot.collapse_id, candidate.message.conversation_seq.max(1))
            {
                continue;
            }
            slot.max_seq = slot.max_seq.max(candidate.message.conversation_seq);
            let input = GateInput {
                kind: slot.kind,
                tier: candidate.tier,
                tag: slot.tag,
            };
            let admitted = self.gate.admit(now, input, &mut slot.gate, device);
            match admitted.slot {
                SlotAction::Loud { count } | SlotAction::Quiet { count } => {
                    slot.latest = None;
                    orders.push(Order::Message {
                        collapse_id: slot.collapse_id.clone(),
                        count,
                        loud: matches!(admitted.slot, SlotAction::Loud { .. }),
                        candidate: Box::new(candidate),
                        replace: false,
                    });
                }
                SlotAction::Defer { due_ms, .. } => {
                    slot.latest = Some(Box::new(candidate));
                    slot.tail_due_ms = Some(due_ms);
                    tails.push((conversation_id, due_ms));
                }
                SlotAction::CountOnly { .. } => {
                    slot.latest = Some(Box::new(candidate));
                }
            }
            if let Some(digest) = admitted.digest {
                orders.push(Order::Digest {
                    conversations: u32::from(digest.conversations),
                    messages: digest.messages,
                });
            }
        }
        (orders, tails)
    }

    /// 取（必要时新建）一个会话的通知状态。还没定下应用、算不出合并键时为 `None`。
    pub(super) fn slot<'a>(
        &self,
        slots: &'a mut HashMap<String, Slot>,
        conversation_id: &str,
        kind: ConversationKind,
        now: i64,
    ) -> Option<&'a mut Slot> {
        if !slots.contains_key(conversation_id) {
            let collapse_id = self.alerts.collapse_id(conversation_id)?;
            if slots.len() >= MAX_SLOTS {
                let oldest = slots
                    .iter()
                    .filter(|(_, slot)| slot.shown.is_none() && slot.tail_due_ms.is_none())
                    .min_by_key(|(_, slot)| slot.touched_ms)
                    .map(|(id, _)| id.clone());
                if let Some(oldest) = oldest {
                    slots.remove(&oldest);
                }
            }
            slots.insert(
                conversation_id.to_owned(),
                Slot {
                    collapse_id,
                    kind,
                    tag: ConversationTag::of(conversation_id.as_bytes()),
                    gate: SlotState::default(),
                    max_seq: 0,
                    latest: None,
                    tail_due_ms: None,
                    shown: None,
                    touched_ms: now,
                },
            );
        }
        let slot = slots.get_mut(conversation_id)?;
        slot.kind = kind;
        slot.touched_ms = now;
        Some(slot)
    }

    /// 本地会话摘要（偏好、标题、类型）。读不到的会话按默认偏好放行、用通用标题。
    pub(super) async fn summaries(&self, messages: &[IMMessage]) -> HashMap<String, Conversation> {
        let mut ids: Vec<String> = Vec::new();
        for message in messages {
            if !ids.contains(&message.conversation_id) {
                ids.push(message.conversation_id.clone());
            }
        }
        match self.stores.conversations.get_many(&ids).await {
            Ok(rows) => rows
                .into_iter()
                .map(|row| (row.conversation_id.clone(), row))
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "reading conversations for notifications failed; using defaults");
                HashMap::new()
            }
        }
    }

    /// 出文案、记进提示台账、交给宿主。
    pub(super) async fn present(
        &self,
        orders: Vec<Order>,
        summaries: &HashMap<String, Conversation>,
        user_id: &str,
    ) {
        if orders.is_empty() {
            return;
        }
        let settings = self.cached_settings().unwrap_or_default();
        let preview = settings.preview;
        let user = user_prefs(Some(&settings));
        let book = self.names(&orders, summaries, user_id).await;
        for order in orders {
            match order {
                Order::Message {
                    candidate,
                    collapse_id,
                    count,
                    loud,
                    replace,
                } => {
                    let message = &candidate.message;
                    let summary = summaries.get(&message.conversation_id);
                    let conversation_type = conversation_type_of(summary, message);
                    let title = conversation_title(&book, summary, message, user_id, self.lang);
                    let sender = member_nicknames_apply(conversation_type)
                        .then(|| sender_name(&book, summary, message, conversation_type))
                        .flatten();
                    let notice_text = match message.content.as_ref() {
                        Some(Elem::Notification(notice)) => {
                            self.previews.preview_text(notice, language_code(self.lang))
                        }
                        _ => None,
                    };
                    let copy = AlertCopy::message(
                        message,
                        &MessageFacts {
                            title: title.as_deref(),
                            sender: sender.as_deref(),
                            mentioned: candidate.mentioned,
                            count,
                            preview,
                            notice_text: notice_text.as_ref(),
                        },
                    );
                    let seq = message.conversation_seq;
                    // 收件箱通知没有 seq，台账记成 1：提示过一次，推送副本就不再响。
                    if let Err(skip) = self.alerts.claim_alert(&collapse_id, seq.max(1), replace) {
                        tracing::debug!(?skip, seq, "notification already shown elsewhere");
                        continue;
                    }
                    let text = copy.render(self.lang);
                    let channel_name = channel(&candidate, loud);
                    let effects = AlertEffects::resolve(loud, &user);
                    self.note_shown(
                        &scope_of(message),
                        Shown {
                            seq,
                            message_id: message.server_id.clone(),
                            title: copy.plain_title().map(str::to_owned),
                            count,
                        },
                    );
                    self.publish_presentation(NotificationPresentation {
                        thread_id: collapse_id.clone(),
                        collapse_id,
                        // 收件箱不是会话：点开去哪由 route 说。
                        conversation_id: if is_user_inbox(&message.conversation_id) {
                            String::new()
                        } else {
                            message.conversation_id.clone()
                        },
                        message_id: message.server_id.clone(),
                        seq,
                        title: text.title,
                        body: text.body,
                        count: count.max(1),
                        sound: effects.sound,
                        vibrate: effects.vibration,
                        channel: channel_name.to_owned(),
                        route: route_of(message),
                    });
                }
                Order::Digest {
                    conversations,
                    messages,
                } => {
                    let Some(collapse_id) =
                        self.alerts.digest_collapse_id(user_id, &self.device_id)
                    else {
                        continue;
                    };
                    let text = AlertCopy::digest(conversations, messages).render(self.lang);
                    let effects = AlertEffects::resolve(true, &user);
                    self.lock_state().digest_shown = Some(collapse_id.clone());
                    self.publish_presentation(NotificationPresentation {
                        thread_id: collapse_id.clone(),
                        collapse_id,
                        conversation_id: String::new(),
                        message_id: String::new(),
                        seq: 0,
                        title: text.title,
                        body: text.body,
                        count: messages.max(1),
                        sound: effects.sound,
                        vibrate: effects.vibration,
                        channel: "messages".to_owned(),
                        route: None,
                    });
                }
            }
        }
    }

    /// 文案要用的名字：会话标题、发送者，一次读齐。
    async fn names(
        &self,
        orders: &[Order],
        summaries: &HashMap<String, Conversation>,
        user_id: &str,
    ) -> NameBook {
        let mut request = NameRequest::default();
        for order in orders {
            let Order::Message { candidate, .. } = order else {
                continue;
            };
            let message = &candidate.message;
            let summary = summaries.get(&message.conversation_id);
            if let Some(summary) = summary {
                request.conversation(summary, user_id);
            }
            request.person(
                &message.conversation_id,
                conversation_type_of(summary, message),
                &message.sender_id,
            );
        }
        let profiles =
            crate::extension::storage::profile_reader(self.stores.user_profiles_reader.as_ref());
        request
            .load(profiles.as_ref(), Some(self.stores.conversations.as_ref()))
            .await
    }

    fn note_shown(&self, conversation_id: &str, shown: Shown) {
        if let Some(slot) = self.lock_state().slots.get_mut(conversation_id) {
            slot.shown = Some(shown);
        }
    }

    /// 聚焦抑制只在应用处于前台时生效：应用在后台时即使宿主的 focus 尚未清空，也不得误静音。
    fn is_foreground_focused(&self, conversation_id: &str) -> bool {
        self.reach.is_foreground() && self.host.load().is_focused(conversation_id)
    }

    /// 同一个出口约束实时与远程提示。静默更新、合并与限频已经关闭的效果不能重新开启。
    fn apply_alert_settings(
        &self,
        presentation: &mut NotificationPresentation,
        settings: &UserNotificationSettings,
    ) -> bool {
        if self.ended() {
            return false;
        }
        if !presentation.conversation_id.is_empty()
            && self.is_foreground_focused(&presentation.conversation_id)
        {
            return false;
        }
        let effects = AlertEffects::resolve(true, &user_prefs(Some(settings)));
        presentation.sound &= effects.sound;
        presentation.vibrate &= effects.vibration;
        true
    }

    /// 远程推送统一作为系统通知交由平台适配器展示；当前聚焦会话保持静默，声振按用户设置收紧。
    pub(crate) async fn route_remote_presentation(
        &self,
        presentation: &mut NotificationPresentation,
    ) -> bool {
        if self.ended() {
            return false;
        }
        if !presentation.conversation_id.is_empty()
            && self.is_foreground_focused(&presentation.conversation_id)
        {
            return false;
        }
        // 冷启动时推送可能先于本地投影恢复。总预算 150 ms，已读进度最多占 100 ms。
        let settings = match timeout(self.clock, Duration::from_millis(30), self.settings()).await {
            Ok(Ok(read)) => read.value.unwrap_or_default(),
            // 读不到设置：载荷的响铃与振动是服务端按用户设置定的，照它展示，不降成静音。
            _ => return !self.ended(),
        };
        self.apply_alert_settings(presentation, &settings)
    }

    pub(super) fn publish_presentation(&self, mut presentation: NotificationPresentation) {
        if self.apply_alert_settings(
            &mut presentation,
            &self.cached_settings().unwrap_or_default(),
        ) {
            self.emit_presentation(presentation);
        }
    }

    fn emit_presentation(&self, presentation: NotificationPresentation) {
        self.host.load().note_system_alert(self.clock.now_ms());
        self.bus
            .emit(SdkEvent::Notification(NotificationEvent::Present(
                Box::new(presentation),
            )));
    }

    pub(super) fn publish_clear(&self, collapse_ids: Vec<String>, all: bool) {
        if collapse_ids.is_empty() && !all {
            return;
        }
        self.bus
            .emit(SdkEvent::Notification(NotificationEvent::Clear {
                collapse_ids,
                all,
            }));
    }

    // ---------------------------------------------------------------------------------------
    // 多端推迟
    // ---------------------------------------------------------------------------------------

    /// 别的设备在用时推迟的提示，`due_ms` 到期再判。
    ///
    /// shortcut: 推迟的提示只在内存里，这期间进程被挂起或杀掉就丢了（已确认，推送不补）；手机在前台
    /// 不推迟，后台能自己提示的进程一般活得过 15 s。要补就把推迟登记进提示台账，由推送入口兜底。
    fn schedule_hold(&self, held: Vec<Candidate>, due_ms: i64, user_id: String) {
        let wait = due_ms.saturating_sub(self.clock.now_ms() as i64).max(0) as u64;
        let center = self.me.clone();
        let clock = self.clock;
        self.tasks.detach(Box::pin(async move {
            clock.sleep(Duration::from_millis(wait)).await;
            if let Some(center) = center.upgrade() {
                center.on_hold_due(held, &user_id).await;
            }
        }));
    }

    /// 推迟到期：在别处读过的不再提示（「在电脑上看了就不再打扰手机」），其余按决策时的档位照常
    /// 提示。提示此刻归推送（切到后台而没有展示方、已托管）时什么都不做。
    async fn on_hold_due(&self, held: Vec<Candidate>, user_id: &str) {
        if self.ended() {
            return;
        }
        if !self.reach.presents_locally() {
            return;
        }
        let handled = positions(held.iter().map(|candidate| &candidate.message));
        let messages: Vec<IMMessage> = held.iter().map(|c| c.message.clone()).collect();
        let summaries = self.summaries(&messages).await;
        let unread = unread_elsewhere(held, &summaries);
        self.admit_decided(unread, &summaries, user_id, self.clock.now_ms() as i64)
            .await;
        if self.reach.presents_locally() {
            self.alerts.note_silenced(&handled);
        }
    }

    // ---------------------------------------------------------------------------------------
    // 尾部刷新
    // ---------------------------------------------------------------------------------------

    pub(super) fn schedule_tail(&self, conversation_id: String, due_ms: i64) {
        let wait = due_ms.saturating_sub(self.clock.now_ms() as i64).max(0) as u64;
        let center = self.me.clone();
        let clock = self.clock;
        self.tasks.detach(Box::pin(async move {
            clock.sleep(Duration::from_millis(wait)).await;
            if let Some(center) = center.upgrade() {
                center.on_tail_due(conversation_id, due_ms).await;
            }
        }));
    }

    /// 尾部刷新到期：静默替换成最新一条与正确计数。被读、被取消、换了登记的到期不算数。
    pub(super) async fn on_tail_due(&self, conversation_id: String, due_ms: i64) {
        if self.ended() {
            return;
        }
        // 定时器可能比墙上时钟早醒几毫秒：按登记的时刻算，不会因此再推一轮。
        let now = (self.clock.now_ms() as i64).max(due_ms);
        let mut reschedule = None;
        let due = {
            let mut state = self.lock_state();
            let CenterState { device, slots, .. } = &mut *state;
            let Some(slot) = slots.get_mut(&conversation_id) else {
                return;
            };
            if slot.tail_due_ms != Some(due_ms) {
                return;
            }
            slot.tail_due_ms = None;
            match self.gate.on_due(now, &mut slot.gate, device) {
                DueAction::Tail { count } => slot
                    .latest
                    .take()
                    .map(|candidate| (candidate, count, slot.collapse_id.clone())),
                DueAction::Defer { due_ms } => {
                    slot.tail_due_ms = Some(due_ms);
                    reschedule = Some(due_ms);
                    None
                }
                DueAction::Nothing => None,
            }
        };
        if let Some(due_ms) = reschedule {
            self.schedule_tail(conversation_id, due_ms);
            return;
        }
        let Some((candidate, count, collapse_id)) = due else {
            return;
        };
        // 提示已交给推送，或用户正在前台看这个聚焦会话：不再补发系统通知。
        if !self.reach.presents_locally() || self.is_foreground_focused(&conversation_id) {
            return;
        }
        let summaries = self
            .summaries(std::slice::from_ref(&candidate.message))
            .await;
        let user_id = self.lock_state().user_id.clone();
        let order = Order::Message {
            candidate,
            collapse_id,
            count,
            loud: false,
            replace: true,
        };
        self.present(vec![order], &summaries, &user_id).await;
    }
}

/// 推迟期间没被读到的：本地会话的已读游标（任一设备读了都会同步过来）还没越过它。读不到会话的照常提示。
fn unread_elsewhere(
    held: Vec<Candidate>,
    summaries: &HashMap<String, Conversation>,
) -> Vec<Candidate> {
    held.into_iter()
        .filter(|candidate| {
            summaries
                .get(&candidate.message.conversation_id)
                .is_none_or(|summary| candidate.message.conversation_seq > summary.last_read_seq)
        })
        .collect()
}

/// 消息在台账里的位置：会话与 seq。
fn positions<'a>(messages: impl IntoIterator<Item = &'a IMMessage>) -> Vec<(String, u64)> {
    messages
        .into_iter()
        .map(|message| (message.conversation_id.clone(), message.conversation_seq))
        .collect()
}
