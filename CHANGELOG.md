# 变更记录

本文件只记录**已发布到 crates.io 的版本**。版本号遵循
[语义化版本](https://semver.org/lang/zh-CN/)。

## 1.2.0 — 未发布

### 新增

- Web 包（L3）：`plugin_bundle_open`、`plugin_bundle_bridge`、`plugin_bundle_host_result`、`plugin_bundle_host_event`、
  `plugin_bundle_close`、`plugin_bundle_prefetch`（`flare_capability_dispatch_json`）。原生端按 SHA-256 内容寻址缓存在
  `{dataRoot}/plugin_bundles/`：从目录镜像地址依次下载，先比大小和摘要再解包，写文件前再查一次路径，解包到临时目录后改名；
  解包后总量 ≤64 MiB 按最近使用淘汰（打开中的不淘汰），目录不再引用的包 24 小时后删除，回滚到旧版本直接命中缓存；Wi-Fi 空闲时
  预取「我」页入口与「+」菜单打开的包。浏览器不解包，只读沙箱域上的 `bundle.json`。
  引擎按信封、握手、包权限和目录授权验证 `plugin.http` 的方法、路径和输入大小。Web 包的命令使用页面生成的 `commandId`，
  同账号登录恢复重放时沿用原值。插件声明的错误按目录语言表返回。`plugin.batch` 最多并发分派 8 个 GET，
  桥计一次配额，Core 按项授权和计费。
  `storage.*` 存在用户库独立表（SQLite 迁移 v6 新表 `plugin_bundle_storage`，每插件每用户 ≤1 MiB，退出登录清空；浏览器存 IndexedDB `flare-plugin-bundle-storage-v1`，按租户、用户、插件分命名空间，配额检查与写入同一事务）。
  `media.read` 只读本插件经引擎为当前用户私有上传过的文件（其他文件一律 `not_found`），走宿主读图片块私有文件的同一路径（`resolve_media_access`；原生先读本地缓存、没有就缓存一份，浏览器读短时地址），
  以 `data:` 地址应答（包的 `img-src` 在各平台都放行 `data:`），文件 ≤4 MiB，超出应答 `payload_too_large`。
  新事件 `plugin.bundle_event`（C 7004，`{sessionId, envelope?, close?}`）：订阅的 `catalog.changed`、`entity.state`，
  目录不再下发时的 `lifecycle.revoked` 与关闭原因（`withdrawn`、`suspended`、`disabled`、`replaced`、`evicted`、`signedOut`）。
  `plugin_page` 的结果在该页有提供给本客户端的 Web 包时带 `bundle: true`（宿主报了运行时、目录下发了所选变体的包、桥版本
  可用；不下载、不建会话），宿主据此只对 Web 包页面调 `plugin_bundle_open`，声明式页面不再先显示「打开中」。
  `present_plugin_message` 对「+」表单与卡片同样带 `bundle: true`，宿主只对标了的表单和卡片「查看全部」试包。
  `people.resolve` 只给会话内昵称或本人昵称（不给当前用户的私人备注）；页面不属于会话时只解析与当前用户同在某个会话里的人。
  `host.capability` 的 `locationOnce` 不需要页面输入，回 `{location}`。
- 插件界面按宿主能力下发：新增 `plugin.set_host_profile`（`{platform, kitVocabulary, nativeAllowlist?,
  bundleRuntime?}`），宿主声明 Kit 词汇、原生能力允许名单与 Web 包运行时，跨会话保留，变化时作废目录读取并重新
  推出最近展示的卡片。读目录（`flare.plugin.ui.catalog`）携带 `{descriptor, digest}`，摘要命中时只续租。引擎词汇 ∩ Kit 词汇、
  `native` 再 ∩ 允许名单、构建号与渠道取 `app.build`、`app.distribution`；没有声明时按第 1 版词汇、不带原生能力。
- 目录按同一词汇宽容读取：不认识的非必需块连同它的动作去掉，读不了的贡献（含 Core 下发的升级占位）显示为
  `upgrade_required`（带 `minBuild`），整页为升级视图；「+」与「我」页条目带 `upgrade`。
- `update.plugin_upgrade_status`（`{minBuild?}` → `{available, build?}`）判断本渠道是否已有这台设备能装、不低于
  `minBuild` 的版本（灰度未命中不算）；`update.open_flow` 打开更新中心现有的更新提示，不受提示频率限制。
- 插件宿主能力通用调度 `capability.plugin_capability_invoke`：三重允许名单（Manifest 声明 ∩ 宿主允许名单 ∩ 用户同意），
  宿主的一步经 `plugin.capability_request` 事件（`{requestId, method, request}`，方法 `consent`、`captureDocument`、
  `pickFile`、`scanCode`、`locateOnce`）交给宿主，宿主用 `plugin.capability_complete`（`{requestId, result}`）
  交回；Rust 嵌入方可用 `IMClient::set_plugin_capability_host` 装自己的 `PluginCapabilityHost`。证件照与选取的文件经
  页面输入声明的私有上传写回 `into` 输入（证件 JPEG 带 EXIF 拒收）；一次定位按声明精度截断（粗约 1 公里、细约 1 米）后
  写回 `into` 指向的同精度 `location` 输入（`{kind: input, input, value: {latitude, longitude, accuracyM, precision}}`）。
- 声明式页面密封操作与 Web 包的 `sealed.run` 复用 `collectSealed` 宿主请求及一次性 HTTP 提交。引擎只在内存中
  持有凭据，离线时不打开宿主面板，未知结果不自动重试。
- 页面操作成功后可以发起声明的旅程。旅程完成后，后续页面从发起操作的 `/operation/…` 与旅程的 `/output/…` 绑定参数。
- 同意记录存在用户库（SQLite 迁移 v5 新表 `plugin_capability_consents`、浏览器 IndexedDB、无库时内存），按
  `(用户, 插件, 能力)` 记 Manifest 大版本与敏感级别；新大版本或更敏感的参数（细定位、视频、共享屏幕）重新询问，
  宿主答 `{decision: "once" | "always" | "deny"}`，只记「始终允许」，「仅此一次」只放行本次请求。`clipboardWrite`、`selectImage`、`selectFile` 免同意。新增 `capability.plugin_capability_consents`
  与 `capability.plugin_capability_consent_revoke`。

- 时间线已证实连续区间：每个会话一组已合并的闭区间 `[from, to]`（seq），区间内每个 seq 本地有行，或已被
  服务端证明没有可见消息。`TimelineCoverageStore`（`StoreProvider::timeline_coverage`）有 SQLite（新表
  `timeline_coverage`）、浏览器（存进同步游标键值 `timeline_coverage:<会话 id>`，经宿主 `saveCursor` 持久化、
  随 `loadSnapshot` 载回，宿主不用改）与内存三种实现。写入来源：连续同步页 `[after+1, 连续到的 seq]`、游标推进
  `[c+1, c']`、冷启动尾页（页内最小 seq 到水位，不从 1 起）、冷启 bundle 与 gap-too-large 重建的快照行（行内最小
  到最大 seq）、回填页（还有更早为 `[页内最小 seq, before-1]`，否则 `[1, before-1]`）、本地清空记录 `[1, F]`；
  单条实时推送不写，本地删除、撤回、过期不改区间。删除会话（连同本地消息）时一并删掉它的区间。
- 时间线视图的其余部分：
  - `view.timeline.open` 可带 `anchor: { messageId?, seq? }` 围绕某条消息打开，目标前后各取半页；本地已被区间覆盖
    时直接读，否则并发发两个请求（以 `before = S+1` 回填半页、以 `after = S` 取半页不推进游标的向新页），快照的
    `anchorKey` 是目标行的行键；`messageId` 本地找不到又没给 `seq` 时返回 `sdk.view.anchor_not_found`。
  - 新增 `view.timeline.load_newer`（与往旧对称，碰到区间边界取向新页，接上最高已证实 seq 时窗口接在最新）、
    `view.timeline.jump_to_latest`（换成最新窗口，以快照推出）与 `view.timeline.snapshot`（当前快照与版本号）。
  - 快照（`TimelineViewSnapshot`）带 `hasOlder`、`hasNewer`、`attachedToLatest` 与 `anchorKey`；脱离最新的窗口不
    追加实时消息，只保证 `hasNewer`。在脱离最新的会话里发送消息时，视图先换成最新窗口（待发送行随之推出）。
  - 按需刷新：撤回、编辑、表情、删除、置顶、标记、保留期、插件状态、已读摘要、发送确认与失败只按 id 重读窗口里
    涉及的那几行，输出 `upsert` 或 `remove`；不带 id 的事件与同步完成在窗口的 seq 范围内重读；正在输入、在线状态
    不再重读时间线；会话事件只换会话摘要，可见下限升高时换成最新窗口。
  - 行键 `IMMessage::row_key()`：`client_msg_id`，没有时 `server_id`，都没有时 `seq:<会话>:<seq>`，发送确认前后
    不变（只用于视图，存储层去重仍用 `timeline_key`）。
  - 窗口改为默认 2,000 行的滑动窗口：往旧翻超过时从新的一端裁掉并脱离最新，往新翻与实时追加超过时从旧的一端裁掉。
  - 消息仓储新增 `MessageReader::get_by_conversation_after`（`seq > after` 升序），SQLite、内存与浏览器实现为单次
    查询；按 id 批量读走已有的 `get_by_client_msg_ids` / `get_by_message_ids`。
- 不推进游标的向新页：`SyncRunContext::detached_page()`（`advances_cursor = false`）与
  `SessionSyncRunner::request_message_page_after_seq_detached`，取 `after_seq` 之后的一页，消息落库、写入区间，
  同步游标留在原处。
- 插件下行的两个类型化事件：`SdkEvent::Plugin(PluginEvent::Realtime)`（插件经宿主能力
  `im.realtime.deliver` 投递的实时包：`pluginId`、`packetType`、`conversationId`、JSON 对象 `payload`、
  `deliveryId`、`expiresAtMs`；过期包与 payload 不是 JSON 对象的包直接丢弃）与
  `PluginEvent::CatalogChanged { version }`（租户插件目录变更通知：先让插件目录失效，再在 0–3 秒随机
  延迟后发出，3 秒内的通知合并为一次）。Rust 侧 `on_plugin_realtime` / `on_plugin_catalog_changed`；
  绑定层事件 `plugin.realtime`（7001，`im://plugin_realtime`）与 `plugin.catalog_changed`
  （7002，`im://plugin_catalog_changed`）。
- 跟进契约层新增的两个会话参与者字段（需要 `flare-proto` 2.1.0）：
  `is_mention_only`（只接收提到我的消息）与 `visible_from_seq`（可见历史下限）。
- `PresenceApi::register_push_token` / `unregister_push_token`：为本设备登记、注销离线推送令牌，
  走 Core API 网关的 `PUT` / `DELETE /api/v1/devices/{device_id}/push-token`（需要带该接口的 Core 网关）。
  用户与租户由网关从 IM 令牌确定，设备取 SDK 配置的 `device_id`；推送通道目前只支持 `getui`。
- 扩展门面补齐两项：`prelude::TlsConfig`（`HttpClient::with_tls` 与 `SdkConfig::ca_trust_tls_config`
  的参数和返回类型）与 `spi::delay`（跨平台异步延时）。业务 SDK 只允许经 `spi` / `model` / `prelude`
  调用 Core SDK，此前要用这两项只能越过门面。
- `spi::ExtensionStore::get_user_profiles`：按 user_id 读身份缓存。业务 SDK 补缓存时可以只补缺、不覆盖资料变更
  投影写下的条目。`ExtensionStore` 的实现者需要补上这个方法。
- `ConversationApi::total_unread`（绑定层 `conversation.total_unread`，返回 `{ totalUnread }`）：Tab 角标用的
  未读总数，规则只在核心一处（`model::total_unread`）：对全部会话求和；已归档会话不计；免打扰会话只计「@我」
  的条数（不超过它的未读数），列表行照旧显示自己的未读数。宿主不再自己对会话列表求和。
- 服务端时钟估计：长连接下行的载荷帧带着服务端时间戳，SDK 以「服务端时间戳 − 本机收到时刻」的近期最大值
  估出本机与服务端的时钟偏差（没连上时偏差为 0）。服务端签发的截止时间都按它判断，见下。
- `IMClient::server_clock`（绑定层 `connection.server_clock`，返回 `{ offsetMs, estimated }`）：把这份估计交给
  宿主。宿主渲染服务端签发的时刻（插件卡的倒计时与截止、冷却结束时刻）时以「本机时间 + `offsetMs`」为当前时间；
  `estimated` 为 false（没有会话，或本次会话还没收到服务端的载荷帧）时沿用宿主上一次拿到的估计，没有就用本机时钟。
- 名字投影：会话、消息、成员与「我」页摘要都带上核心投影出的最终名字 `DisplayName`（camelCase JSON，按
  `kind` 区分：`{kind:"named", text, source}`、`{kind:"members", names, total}`、
  `{kind:"unnamed", entity, idTail}`）。没有名字时给结构化的「无名」（种类 + id 末四位），不输出 id，也不带
  任何文案；文案在 UI Kit。新字段：`Conversation.title`、`Conversation.lastSender`、`IMMessage.sender`、
  `ConversationParticipant.name`、`ProfileCenterSummary.name`。读取时投影、不落库；会话列表的资料只读一次
  `get_many`（此前每个会话一次 `get`）。
- 人名解析链与会话标题解析链两个纯函数经 `spi` 导出（`resolve_person_name`、`resolve_conversation_title`、
  `PersonNameCandidates`、`ConversationTitleInput`、`id_tail`）：人名按别名、群与频道里的会话内昵称、资料名、
  发送时快照取第一个真名字；会话标题按备注、单聊对端人名、业务名、无名群前三位有名成员（不含本人）取。
  「不是名字」只有一个判据：去首尾空白后为空，或等于它所属对象自己的 id。
- `UserProfile.alias`：当前用户给某个账号起的私有标签（业务层里的好友备注），`upsert_user_profiles`
  一并写入，人名解析链里排第一。
- 会话内成员昵称：`ParticipantDisplaySnapshot { conversation_id, user_id, nickname }`，经
  `ExtensionStore::save_participant_display`、`StoreProvider::apply_participant_display`、
  `IMClient::upsert_participant_display_snapshots` 批量写入，与成员同步分开存（SQLite 新表
  `conversation_member_nicknames`；浏览器端只在内存）；群时间线的发送者名批量读它。
- `MessageEvent::SendFailed` 增加结构化 `error: SendFailure { code, machine_reason, message, operation,
  retryable, details }`：服务端拒发时 `machine_reason` 取 `ErrorDetail.reason`（例如 PreSend 拒绝码），
  `code` 为对应的核心错误码名，`details.remoteCode` 为服务端数字码；本地失败给本地 code，`machine_reason`
  为空。绑定层事件 `message.send_failed` 为 `{clientMsgId, reason, error}`；字符串 `reason` 照旧。
- 链路在线时的提示决策（NotifyCenter）：实时到达的消息（同步拉回的不算）按 `flare-im-notify-rules` 决策——提示等级、
  是否点名（解析不出按说不清）、会话的免打扰与仅 @我、超过 1000 人的群没开「全部消息通知」时只提示 @我、用户的
  勿扰时段（设备当地时间）。本人发的、前台正在看的会话里的不提示。前台出应用内横幅，按会话合并、带条数；后台且
  本进程能自己提示（桌面、Web、接上了后台展示方的手机）出系统通知，过闸门（一个会话一条通知、响铃阶梯、设备预算、
  摘要 `d:digest`，吞并的到期补一次静默刷新）；后台提示归推送时不提示。文案与推送服务端同一套规则，用本地会话标题、
  群里的发送者名与应用语言（`app.locale`），按预览设置露出。提示过的记进提示台账，同一条的推送不再响。之后修正：
  会话读到提示过的 seq 时撤掉，展示着的消息被撤回就静默替换成「撤回了一条消息」，回到前台时撤掉已读会话的系统通知
  与摘要；登出、断开时撤掉全部通知、角标归零。
- 三个通知事件（`SdkEvent::Notification`）：`notification.present`（3503，载荷 `NotificationPresentation`：
  `collapseId`、`threadId`、`conversationId`、`messageId`、`seq`、`title`、`body`、`count`、`sound`、`channel`、
  `surface`）、`notification.clear`（3504，`NotificationClearEvent { collapseIds, all }`）、`notification.badge`
  （3505，`NotificationBadgeEvent { count }`，未读总数变化后约 300 ms 报一次，登录后与回到前台各强制报一次）。
  sdk-spec 增加对应的监听 `onNotificationPresent`、`onNotificationClear`、`onNotificationBadge` 与事件名枚举
  `NotificationEventName`。
- sdk-spec 模块 `notification`（`client.notification`）：`setFocus { conversationId? }`、`getSettings` →
  `UserNotificationSettings`、`updateSettings`（`UpdateUserNotificationSettingsRequest`，部分更新，带
  `baseSettingsVersion`）、`setBackgroundPresenter { attached }`；对应 `IMClient::set_notification_focus`、
  `notification_settings`、`update_notification_settings`、`set_background_presenter`。焦点与后台展示方不依赖登录。
  鸿蒙两端这四个方法报 `capabilityUnavailable`。
- 用户级通知设置（`UserNotificationSettings { quietHours?, preview, multiDevice, settingsVersion }`）：上线时经
  `GetUserNotificationSettingsSync` 读取并缓存，写入走 `UserNotificationSettingsSync`；别的设备改了设置时服务端在
  `sync:<用户>` 收件箱发 `flare.user_settings_changed` 信号，引擎重新读取，会话级的 `notify_all` 写进本地会话
  （ext 键 `notify_all`，也随会话摘要与 `ConversationUserSettingsSync` 往返）。
- 大群「全部消息通知」：`conversation.set_notify_all { conversationId, enabled }`（sdk-spec
  `setConversationNotifyAll`，`ConversationApi::set_notify_all`）与置顶、免打扰同一条路——先写本地（新的
  `ConversationWriter::set_notify_all`，SQLite、内存与浏览器存储都改 ext 键 `notify_all`）、标记待同步、经
  `ConversationUserSettingsSync` 发给服务端；服务端没有收下时本地退回原值并返回错误，两种结果都发
  `conversation.updated`。待同步的设置补发时一并带上它。对外会话模型新增 `notifyAll`（与 `isMuted`、
  `isMentionOnly` 并列，读取时由 ext 投影，从没开过为 false）。
- `notification` 模块新增两个只在原生端可用的方法（浏览器报 `OperationNotSupported`，鸿蒙两端报
  `capabilityUnavailable`）：`setSnapshotDirectory { directory? }`（`notification.set_snapshot_directory`，
  `IMClient::set_notification_snapshot_directory`）与 `backgroundRefresh { budgetMs }` →
  `BackgroundRefreshResult { completed }`（`notification.background_refresh`，`IMClient::background_refresh`）。
- 触达诊断 `diagnostics.reach { notificationPermission?, batteryExempt?, backgroundRestricted?, autoStartSettings?,
  standbyBucket?, lastExit?, lastExitAtMs? }` → `ReachDiagnosis { status, level, checks, lastAlertAtMs?,
  lastRemotePushAtMs?, catchUpAlerts, report }`（`IMClient::diagnose_reach`，走 `flare_sdk_invoke_json`，鸿蒙两端报
  `capabilityUnavailable`）：平台带上只有它读得到的设备事实（没带的不出对应的项；未知字段、取值集以外的值报
  `InvalidParameter`），引擎合上触达计划、推送绑定与 `deliverable`、常驻三项、策略和链路阶段，判出排好序的检查清单
  （`notifications`、`push`、`residentLink`、`batteryOptimization`、`standbyBucket`、`lastExit`、`autoStart`、`link`，
  状态 `ok` / `advice` / `warn` / `fail`，带不透明的动作 id），外加本进程的三项提醒统计（只在内存）和一份已脱敏的
  JSON 报告（`flare.reach-diagnosis/v1`，不超过 4 KiB，只有枚举、布尔、计数、毫秒时间和推送渠道名）。只读内存，
  不联网，登录前也能调。
- 后台触达计划 `lifecycle.report_reach_facts { residentSwitch?, residentRunning?, powerSaver? }` →
  `ReachPlan { level, backgroundLink, periodicCatchUp }`（`IMClient::report_reach_facts`，走 `flare_sdk_invoke_json`，
  鸿蒙两端报 `capabilityUnavailable`）：平台报常驻开关、常驻服务在不在跑、省电模式（没带的保持上次的值），引擎加上
  推送是否可用（权限、已确认的绑定、服务端说通道可投递）和接入策略 `LinkPolicy::allow_resident_link`，立即答复档位
  （`push` / `link` / `periodic` / `foreground`）、要不要保留常驻服务、要不要排周期补拉。不联网，登录前也能调。
  推送登记与读回带上服务端的 `deliverable`（旧服务端不带算可投递），记进推送日志；每次连上都后台对账一次，对已确认
  的绑定也读回一次 `deliverable`，读不到保留旧值、不记错误。
- 补拉提醒：在后台、本进程出系统通知、而档位不是 `push` 时，同步补回来的消息（重连、热启动、后台被拉起）照实时的
  决策与闸门提示：仍未读、台账里没有的才提示，同会话合成一条带条数，整批最多响一次。首次登录拉的历史不提示。
- 平台闹钟唤醒 `lifecycle.wake { budgetMs }` → `WakeResult { online, nextWakeInMs? }`（`IMClient::wake`，走
  `flare_sdk_invoke_json`，鸿蒙两端报 `capabilityUnavailable`）：Android 的 while-idle 闹钟叫醒设备时调用，预算最多
  用 30 秒。链路在、距上次知道它活着已到「后台间隔减验活窗口」就立即验活、等 PONG（窗口过去没判死也算活着），
  没到期不发包；验活判死照常立即重连，补完同步答复；链路不在时照推送唤醒连上（来源 `alarm`），补完同步或预算用完
  答复。`nextWakeInMs` 是上次知道链路活着的时刻加当前（学到的）后台间隔减现在，链路不在时为完整的后台间隔；前台、
  托管的平台（iOS）、没有可用会话时为空，宿主据此停掉闹钟。
- 给 iOS 通知扩展的通知快照：会话装上期间在宿主给的目录写 `snapshot.json`（最近 500 个会话的本地标题、免打扰、
  仅 @我、是否多人，联系人显示名，预览设置，按应用语言渲染的五句固定文案），变化后去抖 2 秒、原子替换、内容不变
  不重写，不超过 256 KiB（先丢名字，再丢最久没动的会话）；登出、断开、换账号时删掉。
- 推送到达回执：`handleRemoteMessage` 处理的当前账号的推送记路径 `app`，扩展写的 `receipts.log` 在会话装上、
  回到前台、后台刷新之后读进来记路径 `extension`（每行带推送发给的账号 `u`、`n`，不是当前会话账号的行丢掉）；
  按（合并键、seq、通道）去重，队列存在数据根下 `push-receipts.json`（最多 500 条），每批用会话当前的 Core
  凭据（刷新、续期之后的那枚）报给 `POST /api/v1/push/receipts`（每批最多 100 条，凭据过期时续期一次再发，
  4xx 丢弃，续期失败的 401、5xx 与网络错误留着，平时最多 30 秒一次）。
- 后台刷新：一次唤醒（与带预算的推送唤醒同一套，已有唤醒在跑时并入），等链路补完同步或预算（最多 25 秒）用完，
  收尾时读回执、报回执、写出快照，然后回到原来的做法（iOS 交回推送通道并关掉链路）。链路状态机的唤醒新增
  「等结果」与「提前结束」。
- 链路参数由宿主给：`IMClient::set_link_policy(LinkPolicy)`（接入策略的心跳节奏与竞速间隔，下一条连接起生效，
  判死超时 < 2 × 前台间隔或后台间隔 < 前台间隔的拒绝）。`DEVICE_STATE` 带这条连接此刻的心跳间隔
  （`heartbeat_interval_sec`，前台报前台间隔、后台报当前后台间隔），服务端据此放宽空闲期限。竞速模式下后台发起的
  新连接只走 WebSocket。
- 后台心跳学习（保留链路的手机，只在 WebSocket 链路上）：按网络指纹，从策略的后台间隔起步，后台连续 3 次心跳得到
  应答拉长 30 秒，上限为 540 秒与服务端在 CONNECT_ACK 里声明的心跳上限中较小者（没声明时 240 秒），拉长后重报
  设备状态；QUIC 链路后台用策略的后台间隔。后台空闲时在间隔 I 上断了，记下这张网的上限 I − 30 秒（连同学到的
  时刻）并退回去，上限 7 天后作废，这张网从策略的后台间隔重新探。
  新间隔立即用到当前连接，前台节奏与判死超时不动；学习表存在数据根下 `link/heartbeat-learning.json`（最多 64
  张网，最久没用的先淘汰）。
- 真栈脚本 `scripts/live_stack.py` 加上 Push Proxy、Push Server、Push Worker（离线任务走开发用的 `outbox` 后端，
  落在推送 Redis 的一条 Stream 里；NATS 改为带口令，满足推送进程的 `broker-isolated` 来源要求），IM Server 二进制
  没编时跳过 IM Server；编排服务与消息接入只认单 Cell 默认地址的那两个下游（会话服务、Storage Reader），默认端口空闲时
  在回环上桥到本栈端口。`env` 多给 `LIVE_SMOKE_PUSH_REDIS`、`LIVE_SMOKE_PUSH_OUTBOX`。
- 全栈验收 `tests/reachability_acceptance.rs`（全部 `#[ignore]`，跑法见文件头）：经可开关的 TCP 中继模拟应用被杀，
  读出 outbox 里的任务信封，断言设计文档完成定义 1、4 到 13 中服务端看得到的条目（时延、合并键、处置、条数、
  响铃与厂商调用上界、修正、勿扰、大群、登出与被踢、seq 连续、决策链与到达回执）。

### 变更

- SQLite 存储收成一个包：`flare-im-core-engine-storage-sqlite-im` 并进 `flare-im-core-engine-storage-sqlite`（目录
  `storage/sqlite`），不再单独发布。IM 仓储与账号开库（`sqlite()`、`encrypted_sqlite`、`repos`、`provider`）在包根，原来的
  连接池与 schema 注册移到 `pool` 模块：`flare_im_core_engine_storage_sqlite_im::` 改为 `flare_im_core_engine_storage_sqlite::`，
  `flare_im_core_engine_storage_sqlite::{open_pool, register_schema_init, ..}` 改为 `flare_im_core_engine_storage_sqlite::pool::{..}`。
- `flare-im-core-engine-ffi`（`bindings/c`）与 `flare-im-core-engine-wasm`（`bindings/wasm`）设 `publish = false`，不再发到
  crates.io；它们是各平台包的构建输入，构建方式不变。
- 媒体消息改由调用方声明来源（破坏性）：`create_image` / `create_image_with_thumbnail` / `create_video` /
  `create_audio` / `create_file` 收 `MediaSource`（`Uploaded { id }` / `Path` / `Uri` / `Blob`），
  `create_image_group` 收 `Vec<ImageGroupBuildItem>`；绑定参数 `imageId` / `videoId` / `audioId` / `fileId` →
  `source: {kind, value}`，图组 `images[].imageId` → `images[].source`。`send` 只上传消息
  `localState.pendingUploads` 里的本地来源，不再从字符串猜；`create_with_content` 不再触发上传。本地 SQLite
  `messages` 表加 `pending_uploads` 列。上传端口 `MediaSourceDescriptor` / `MediaSourceKind` 改名
  `UploadInput` / `UploadInputKind`，删除 `extract_media_source`。
- 数据面「租户」统一改称「应用」（破坏性）：`SdkConfig.tenant_id` / `tenantId` → `app_id` / `appId`，
  `DEFAULT_TENANT_ID`、`normalize_tenant_id`、`TenantNoticePort`、`TENANT_UNAVAILABLE`、`TENANT_NOTICE_SOURCE`
  （值 `flare.app_notice`，载荷 `appWide`）、`ActionRequiredReason::TenantUnavailable`（`appUnavailable`）等同步改名；
  HTTP 头 `x-tenant-id` → `x-app-id`；`client.update_access_token` 参数 `tenantId` → `appId`；本地 SQLite 插件表列与
  IndexedDB 插件记录字段 `tenant_id` / `tenantId` → `app_id` / `appId`，不迁移旧列。
- `media.resolve_access` 改为纯读（`source: remote`）：删去 `autoCache` 参数与读路径上的一切缓存写入和后台任务；带
  `conversationId`/`messageSeq` 时仍先由网关授权该可见附件，再用本地缓存或返回短时地址。缓存写入只经命令
  `media.cache_remote`：新增同样成对的消息引用（先授权再命中缓存或下载），同一文件并发调用只下载一次、同时最多 4 个文件，
  单个条目 ≤32 MiB（超出报 `ResourceExhausted`，不进缓存）。`MediaApi::resolve_media_access_opts(_with_reference)` 换成
  `resolve_media_access_with_reference`，`cache_remote_media` 增加 `reference` 参数。
- 会话列表和时间线查询只生成读模型。SQLite 在打开账号库时恢复历史投影，账号准备流程修复本地会话身份和缺失的频道字段。
- `IMClient` 由客户端入口持有，设备状态与会话任务由 runtime 句柄管理。活跃账号的 `bus` 和 `bus_sync` 返回 `SessionEvents`。登录回调接收订阅句柄和受会话校验的 `MessageApi`，宿主继续通过 `StoreProvider` 或 `AccountStoreOpener` 注入仓储。
- Core Engine 的源码按固定子域组织。应用层分别持有命令与查询，运行时负责装配、会话任务、链路、事件分发和实时视图。账号总线分别统计回调溢出，退役会话中的任务与重放按原会话隔离。
- Rust 宿主通过 `StoreProvider`、`storage::AccountStoreOpener` 和 `IMClientBuilder::media_service` 或 `media_upload` 注入适配器。SQLite 可通过 `SqliteAccountStore::open_with_config` 打开仓储，IndexedDB 经 `storage::cache` 在宿主事务提交后更新热缓存。
- 通用 HTTP 通过 `IMClient::service_http` 和受控路由调用。Rust 宿主使用 `IMClient::set_plugin_file_route(service_http, route_id)` 绑定插件私有文件的可信路由，Core 在每次传输时解析当前地址。
- 服务器读回验证工具通过 `cargo run --features dev-proofs --example partition_message_proof` 启动。

- `plugin_ui_invoke`、`plugin_ui_action` 与页面动作不再接受 `nativeAllowlist`，原生能力以宿主资料为准；
  `plugin_ui_resolve`、`plugin_ui_action` 里宿主交回的目录按宿主资料的词汇读取。

### 修复

- 插件卡在会话列表里的摘要原先写死成「[清单名称] 卡片摘要」：名称按应用默认语言（常是英文），摘要是插件发卡时写的
  中文，读者换语言也不变；卡片状态变了（通话被拒绝、日程被取消）摘要也不变。现在卡片消息收到、它的状态层变了或
  被呈现时，引擎在后台用本地目录按卡片文档的每种语言算好「[文档标题] 摘要 · 最后一个可见状态」，写进摘要载荷的
  `pv`（语言 → 一行），是会话最后一条时一并改会话摘要并发 `ConversationEvent::Updated`；展示端按读者语言挑，
  没有 `pv` 时照旧显示 `d`。消息存储新增 `update_text_preview`（SQLite、内存、IndexedDB）。
  会话视图、会话投影和消息重新落库都按消息内容重算摘要（`IMMessage::text_for_storage`），原先会把存好的 `pv` 丢掉，
  列表仍显示 `d`；现在重算出的是同一张卡（同为插件卡、`d` 相同）时沿用存下的 `pv`。
- 不属于会话的 Web 包页面（从「我」打开的记录页、看板）调 `people.resolve` 时只认出本人：「同在某个会话里」
  只查成员分页表，而这张表只在显式同步群成员后才有数据，所以单聊对方和同群成员都被当成陌生人，页面只能显示 ID
  尾号或占位名。现在也按本地会话摘要的成员预览判断：单聊双方完整，群聊取预览里的最多 10 人。
- 时间线视图的 `hasMore`（hasOlder）只由已证实区间、可见下限与窗口之下的本地行决定，不再按「本地页装满没有」或
  「最旧一条是不是 seq 1」去猜：会话第一条消息的 seq 大于 1（前面是已读回执等事件）、新成员只能看到下限之后的
  历史、清空过记录的会话，翻到起点后不再一直显示「加载更多」。事件触发的重读改为在窗口的 seq 范围内重读，不再
  按打开时的「最新窗口」整窗替换：到达起点后表情、撤回、删除、同步完成不会让「加载更多」重新出现，超过 100 行的
  窗口也不会被截短。`conversation.open_timeline` 用同一规则。
- `view.timeline.load_older` 只在区间内读本地，碰到区间边界以边界为锚回填，窗口紧挨缺口时以窗口最旧一行为锚
  回填；回填失败时先把区间内已经读到的连续行并入窗口，再返回错误，不越过缺口去读更旧的本地行（此前本地页装满就
  不回填，会从 seq 990 直接跳到 seq 36）。打开时的最新窗口同样停在缺口处，只有比最高已证实 seq 新的行（刚收到的实时消息）照常显示。
- `sync.conversation_history_backfill` 从接着最新消息的那段区间的起点往旧补，不再从本地全局最旧一条往前补；没有
  任何区间时从会话已知最新 seq 之上开始。
- 名字列不再写入 id 或写死的文案：首条消息建出的壳会话、修复单聊 channel、新建会话、未命名的成员集合群
  （原为 `群聊(<id>、<id>)`）、消息落库顺带建出与从消息补出的会话、会话展示快照的 id 与中文兜底
  （「群聊 / 单聊 / 系统通知…」）、单聊从资料取名、把备注复制进名字列、资料变化时回写单聊名字与最后发送者名，
  都不再往 `display_name` 写 id；写入时等于自己 id（对端、群或会话 id）的名字一律存空串。本地 SQLite
  升到 v4 时一次清空存量里等于 `channel_id` 或 `conversation_id` 的名字，浏览器端在载入本地快照时清空并写回。
- 时间线读取不再用 id 盖掉发送时快照：身份缓存里有这个人但没有名字时，`sender_display_name` 不写成 user_id。
- 资料变化不再覆盖会话成员的昵称（群昵称），只同步头像；受影响会话除单聊对端与最后发送者外，加上此人在成员预览
  里的无名群，各存储（SQLite、内存、浏览器）都返回受影响会话并发出 `ConversationUpdated`。
- `build_location` 校验坐标：非有限数、越界或 (0, 0) 返回 `sdk.message.location.invalid_coordinate`
  （`InvalidParameter`）；(0, 0) 无法与「没有坐标」区分，赤道上的点如 (0, 100) 照常。
- 未读总数：`bootstrap_home`（及会话列表视图）的 `totalUnread` 此前先截断到首屏条数再求和，且不排除免打扰
  会话，总数随首屏条数变化；改为对全部会话按 `total_unread` 的规则求和。
- 设备时钟与服务端不一致时，服务端签发的截止时间改按服务端时钟判断：插件目录的 `validUntilMs`（Core 签发为
  服务端时间 + 30 秒；设备时钟快 30 秒以上时，所有插件卡与「+」入口都失效），插件实时包的 `expires_at_ms`
  （交给宿主的 `PluginRealtime.expires_at_ms` 换算到本机时钟），接入令牌 `exp` 的刷新时机（设备时钟快过令牌
  有效期时，此前每 5 秒刷新一次），以及离线推送绑定提交的 `expiresAtMs`（服务端只接受自己时钟上未来 10 分钟
  以内的值；设备时钟慢 2 分钟或快 8 分钟以上时，此前绑定一直被拒）。
- 合并转发条目的 `plain_text` 改为可读文字：这条消息不随读者语言变化的那段（正文、标题、说明，插件卡的
  「[插件名] 卡片摘要」，不读卡片数据），与会话列表摘要同一套规则；只能用类型词表达的消息（无说明的图片、
  文件、贴纸、投票等）为空串，展示端按条目里的完整内容在读者语言里补。此前写的是会话列表的存储预览 JSON，
  界面原样画出 `{"k":"im.preview.custom"}`。
- 转发记录给源消息的发送者署名：先取宿主交来的消息上的显示名（身份缓存的当前名字），再取发送时的快照名，
  仍缺的按 sender_id 查身份缓存；账号 id 不当名字。此前只读快照名，服务端不填它，记录里一律「未知发送者」。
- 登出时的在线状态登出不再必然失败：网关回的是 `{"success": bool}`，SDK 却按空体解码，
  每次都记「parse http json failed: error decoding response body」再退回直接断开传输。
  `success: false`（Online 没结束会话）现在按失败处理。
- 服务端以 `TENANT_UNAVAILABLE` 踢线或拒绝建连时，SDK 发出
  `KickedOff { reason: "TENANT_UNAVAILABLE" }` 并终止会话，不再自动重连、不再为它换令牌；
  断开后的第一次重连快照也不再提前换令牌。建连失败保留服务端给的错误类别（鉴权类、
  `PERMISSION_DENIED`），不再一律降级成 `CONNECTION_FAILED`。
- 服务端暂时放不了行时（网关读不到租户状态等，flare-im-transport 1.1.1 以 `SERVICE_UNAVAILABLE`
  拒绝建连），建连错误保留 `SERVICE_UNAVAILABLE`，不再降级成 `CONNECTION_FAILED`；
  会话中的重连循环把它当可重试，照常退避重连，不换令牌、不终止会话。新增回环集成测试
  `tests/transient_rejection_reconnect.rs`：本机起 flare-im-transport 服务端，驱动 SDK 走完整的
  断线、被暂时性拒绝、退避、再连上的循环，并以 `TENANT_UNAVAILABLE` 终止会话作对照。
- QUIC 连接被踢后迟迟不重连、断开被误报成令牌被拒，根因在 flare-im-transport 客户端，随其修复一并生效。
- 同一账号在同一平台的新设备登录、本设备被服务端顶下线时（「已在别处登录」），SDK 可靠地发出一次
  `KickedOff { reason: "DEVICE_CONFLICT" }` 并终止会话：状态置为 Disconnected，重连监视器不再重连，
  令牌刷新等会话监视器随会话结束收手；恢复要由应用重新登录（`login`，或业务层重新建立 IM 会话）。
  此前同一次踢线随帧到达顺序有两种结果：要么停在「看似 Ready、实际不可用」（不发 `KickedOff`，
  之后发送与同步都是 `NOT_CONNECTED`），要么被当成对端断开、几秒后被重连监视器连回去，又把新设备
  顶下线。根因在 flare-im-transport 客户端（被踢的断开没有可靠上报），随其修复一并生效；`KickedOff` 的
  原因从 `设备冲突：<说明>` 变为类型化的 `DEVICE_CONFLICT`（即 `flare_im_transport::common::kick::DEVICE_CONFLICT_REASON`）。
  新增回环集成测试 `tests/device_conflict_kick.rs`：两台同平台设备，第二台登录后第一台收到
  `KickedOff`、会话终止、几个退避周期内没有重连，重新登录后恢复。
- 发送被服务端暂时拒绝时不再判失败。SendAck 错误码为 `UNAVAILABLE`、`TIMEOUT`、`RATE_LIMITED`、
  `SLOW_DOWN`、`NEEDS_RETRY` 时（例如 message-ingest 读不到租户投影，或同一条消息首发仍在处理），
  可靠队列让消息保持发送中，退避后用同一个 `client_msg_id` 重发；ingest 按它做摄入幂等，不会多出
  一条消息。退避从 1 s 起翻倍，封顶 30 s，带 ±20% 抖动。重发与发送失败共用 `ack_max_retries`
  的次数预算，用完后按服务端给的原因判失败。其余错误（含 `TENANT_UNAVAILABLE`）仍立即判失败。
  重发期间应用收不到错误 SendAck。新增回环集成测试 `tests/transient_send_rejection_retry.rs`。
- 经 `IMClientBuilder::config` 设置的 `reconnect_interval_secs` 与 `max_reconnect_attempts` 现在也作用于
  SDK 的重连循环。此前这两项只传到 flare-im-transport 客户端，SDK 自己的循环仍按 `init()` 的覆盖项或默认
  5 s、不限次数退避。两处都设置时，`init()` 的覆盖项优先。
- 会话结束时（登出、断开、重新登录、终止会话、销毁客户端），该会话的重连监视器立即停止。此前它会
  睡满当前退避，醒来后在已结束的会话上记一条「SDK reconnect succeeded」。
- 服务端停机（flare-im-transport 下发 CLOSE(`SERVER_SHUTDOWN`)，或 WebSocket 1001、QUIC 应用关闭带来同一
  原因）后，重连循环的第一次尝试在 1–5 s 之间随机等一段，之后照常按退避（封顶 30 s、±20% 抖动）。
  此前停机后按错误处理：发送前的惰性重连立即重试，撞上还没起来的实例，所有客户端同一刻涌向刚起来的
  实例。新增回环集成测试 `tests/server_shutdown_reconnect.rs`。
- 会话结束时，状态快照、终局事件、令牌刷新三个监视器也立即停止。此前令牌刷新监视器要睡到下一次
  刷新（可能几十分钟后）、另两个要等到下一条连接事件，才发现会话已结束。
- 会话在一次重连期间（或开始之前）结束时，这次重连返回明确的错误（`NOT_CONNECTED`，
  「session ended before the reconnect completed」），不再返回成功；网络切换触发的主动重连
  （`notify_network_change`）因此不会向应用报告一次不存在的成功。
- 重连被拒时按错误码（`PERMISSION_DENIED`）识别租户不可用，不再在错误文本里找
  `TENANT_UNAVAILABLE`；断开原因按类型化原因整体比对。
- 重连退避的抖动按毫秒取值。退避本身不变（从配置的间隔起翻倍、封顶 30 s、±20%），但此前按整秒
  取值：5 s 间隔的第一次重连只落在 4、5、6 s 三个点上，服务端重启或暂时拒绝（`SERVICE_UNAVAILABLE`）
  后同一批断开的客户端被分成三拨同时涌上来。
- 调度与恢复路径的失败改为记日志，不再静默吞掉。此前这类失败没有任何信号，
  只能靠用户报障才发现。
- 长连接断开后只有一条重连路径：会话的重连监视器。此前 flare-im-transport 客户端还会在断开后的下一次发送时
  自己重连，与监视器新建的客户端并行：旧客户端带着建连时的令牌连上，监视器又新建一个，同一用户可能
  出现两条连接（网关按设备冲突处理），旧客户端连上后也没有重连后的同步。现在 SDK 建连时关掉 flare-im-transport
  的发送前重连（`with_reconnect_on_send(false)`，需要含它的 flare-im-transport），断开后不经可靠队列的发送
  （撤回、已读回执、输入状态、同步请求等）直接返回连接错误。
- 连接以错误终止时（flare-im-transport 的连接错误是终止事件，例如读到非法帧、读写出错），SDK 除了原有的
  `ServerError` 还发一次 `Disconnected { reason: "transport error: …" }`，重连监视器据此重连。此前
  只有 `ServerError`，监视器不动，状态停在 Ready、连接却已经死了，要等下一次发送把旧客户端拉起来。
  协议竞速（同时配了 `ws_url` 与 `quic_url`，原生端与 Tauri 的默认）下也一样，这需要不再按文本过滤
  竞速错误的 flare-im-transport：此前 flare-im-transport 在竞速模式下把选中的 WebSocket 连接的协议错误当作关闭未选中
  连接的正常错误吞掉，SDK 什么也收不到；发送前重连关掉之后，再没有别的路径把连接拉起来。
- 可靠队列：一次发送尝试没能发出去（未连接、写失败、发送超时）的消息，在长连接恢复时立即重发，
  不再等到发送超时（`ack_timeout_secs`，默认 10 s）。重试次数照旧累计。
- 不经可靠队列的直发路径（存储不带 PendingSend 仓储时）没有暂时性重试，已在
  `SendMessageCommand::execute` 与 `src/infrastructure/README.md` 注明：生产登录路径（SQLite、加密
  SQLite、Web 的 IndexedDB）都带 PendingSend 仓储、走可靠队列，只有 `in_memory_empty_im_provider`、
  运行时 `StorageKind::Memory` 与 `FlareAppClientBuilder` 在登录前的默认存储会走它。
- 新增回环集成测试 `tests/single_reconnect_path.rs`：经本机 TCP 中继切断连接或注入非法帧，断言断线
  期间的发送不建连、只由监视器在退避后重连一次、全程最多一条连接，断线期间发出的消息在重连后立即被
  接收；协议竞速下（QUIC 不可达、WebSocket 胜出）连接以错误终止时同样由监视器重连。服务端停机用例
  （`tests/server_shutdown_reconnect.rs`）现在也能单独验证监视器的停机暂停：此前旧客户端的惰性重连会
  先把连接恢复。
- 断线时不经可靠队列的操作（撤回、编辑、删除、表情回应、置顶与标记、已读回执、同步请求、能力包与
  自定义数据）立即失败，错误码按原因给出：长连接不在时为 `NOT_CONNECTED`（C ABI
  `FLARE_ERR_NOT_CONNECTED`），连接或网络超时为 `OPERATION_TIMEOUT`，写入失败照旧为
  `CONNECTION_FAILED`（同步请求为 `GENERAL_ERROR`）。此前 `PacketSender` 把 flare-im-transport 返回的
  `NOT_CONNECTED` 一律改成 `CONNECTION_FAILED`（同步请求改成 `GENERAL_ERROR`），应用分不清「没连上，
  等恢复后再试」与「发送途中出错」。输入状态照旧是有损信令，断线时丢弃、返回成功。README 的
  「Outbox 和同步」一节写明了这些操作的断线行为与应用侧的处理建议。
- 重连监视器收到过期的断开事件（它在队列里排着时，之前的一次重连已经成功）时，传输层仍连着就不重连、
  也不报 `Reconnecting`，只重发一次当前状态。此前照常报一次 `Reconnecting`，退避之后才发现已经连上，
  界面上平白闪一次「重连中」。
- 协议竞速（原生端、Tauri）在 UDP 被静默丢弃的网络里经 WebSocket 连上，不再在竞速时限处整体失败；
  WebSocket 胜出时不再多拨一次。根因在 flare-im-transport 客户端，随其修复一并生效；回环用例
  `tests/single_reconnect_path.rs` 的竞速用例不再需要把连接超时调短，并断言一次建连只拨一次。
- `media.user_download_get_saved_path` 只返回仍在磁盘上的文件：用户删掉或挪走了保存的文件，
  它删掉这条下载记录并返回 `null`，客户端据此把「在文件夹中显示」换回「下载」。

### 移除

- 活跃账号的 `IMClient::stores`、`IMClient::stores_async` 与 Tauri `SdkState::stores`。宿主可以在开启账号时保留自己提供的存储实现。
- 根级 `delay`。Rust 扩展可使用 `spi::delay`。
- `prelude::{Codec, DownlinkPayload, ProtobufCodec, PacketSender}` 与 `IMClientBuilder::codec`。自定义内容和实时包通过 `spi::ContentCodec`、`spi::RealtimePacketHandler` 扩展。
- Rust 传输实现和凭据上下文的公开出口，包括 `HttpClient`、`HttpRequestContext`、`HttpCredential*`、`media_http_client`、`plugin_file_http`、`set_plugin_file_http` 和 `http_request_context`。
- `RuntimeAssembler`、`NativeRuntimeAssembler`、`RuntimeComponents`、`RuntimeConfig`、`SqliteRuntimeAssembler` 与 `IMClientBuilder::runtime`。Core 按类型化输入装配平台实现。
- Rust 发行接口中的 `generate_core_token`、`CoreTokenConfig`、可变内存仓储实现、测试密钥存储和 `storage::spawn_background`。本地签发代码归入开发支持。`storage::in_memory_im_provider` 继续提供完整的内存仓储契约。

- 回落到 id 的名字访问器：`UserProfile::display_name()`（没有资料名时返回 user_id）、`IMMessage::display_name()`、
  `Conversation::last_sender_display_name()`，以及「我」页摘要的 `ProfileCenterSummary.display_name`（名字只在
  `name`，`ProfileCenterSummary::with_name_from` 按人名解析链取）。旧字段 `lastSenderNickname` 在缓存里的资料没有
  名字时不再写成发送者 id，只放真名字或空串。
- 名字投影的新字段改为必填：`Conversation.title`、`IMMessage.sender`、`ConversationParticipant.name` 不再是
  `Option`，SDK 交出的值一律带；`lastSender` 仍只在有最后一条消息时带。没有经过读取投影的值带它自己能说明的名字
  （消息为发送时快照，成员为会话内昵称，都没有时为结构化的「无名」）。宿主发回的消息可以不带 `sender`。

- 时间线视图的旧增量与返回值：`ViewDelta::Timeline` 的 `ops`（insert / update / remove / move 带下标）与 `has_more`
  换成按行键的 `prepend` / `append` / `upsert` / `remove` / `reorder` 加三个状态字段，`conversation` 只在变化时带；
  `ViewLoadOlderResponse`（含 `has_more` 与 `update`）换成只有 `{viewId, loadedCount, revision}` 的
  `TimelineViewPageResponse`，窗口的变化只经 `view.updated` 推出；`ViewUpdate` 与 `ViewOpenResponse` 增加按视图
  严格递增的 `revision`，宿主发现跳号时取 `view.timeline.snapshot` 整体替换。会话列表视图的增量不变。打开时间线的
  默认页大小由 20 改为 40。

- 通话专用代码：`rtc_ids`、`call_event`、内置插件 `AvCapabilityPlugin`、`CapabilityApi::rtc_*` 与
  `RtcSfuSubscriptionRequest`、Tauri 命令 `sdk_rtc_ice_config_snapshot`。通话改为托管插件 `flare.call`，
  经 `dispatch` 调用，状态以 `PluginEvent::Realtime` 到达。
- 未类型化的能力包事件 `MessageEvent::Capability`（事件码 2007，`im://message_capability`）、
  `on_capability` 与注册表的能力包观察者，由上面两个插件事件取代。
- 上行 `send_capability_packet`：网关丢弃上行能力包，插件上行一律走 HTTP 能力调用。
- 事件 `notification.message_sound`（`NotificationEvent::MessageSound`，事件码 3502，`im://message_sound`）：
  由 NotifyCenter 的 `notification.present` 取代，3502 不再使用。`NotificationInboundPipeline::with_conversations`
  一并删除。

### 依赖

- `flare-proto` / `flare-grpc-proto` → 2.1.0，`flare-im-transport` → 1.1.1。
  后者含三批 RUSTSEC 修复，**建议一并升级**。
- 新增 `flare-im-notify-rules` 0.1.0（路径依赖，与推送服务端共用的提示规则，无 IO、可编进 wasm）。

## 1.1.0 — 2026-08-03

与契约层 `flare-proto` 2.0.1 对齐的发布。
