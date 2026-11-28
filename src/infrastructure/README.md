# Core Engine 基础设施

基础设施实现领域端口，负责协议、网络、持久化与平台 I/O。`runtime/assembler` 选择适配器并装配会话。应用用例和领域规则分别位于 `application` 和 `domain`。

| 目录 | 职责 |
| --- | --- |
| [`protocol/codec/`](protocol/codec/) | 根据链路声明的载荷类型解码 Protobuf，校验载荷上限，构建已读与输入状态控制包。 |
| [`protocol/wire/`](protocol/wire/) | 在 Protobuf 消息与领域值之间转换。 |
| [`protocol/`](protocol/) | 上行包发送、请求与 ACK 关联、送达确认。 |
| [`transport/socket/`](transport/socket/) | 长链路适配、字节收发与连接代际筛选。 |
| [`transport/http/`](transport/http/) | HTTP 端点路由、身份作用域、重试、响应解码和预签名传输。生产引擎通过认证接口接收令牌。开发签发工具位于 [`tests/support/`](../../tests/support/core_token.rs)。 |
| [`persistence/`](persistence/) | 内存仓储、存储快照、检索投影与时间线覆盖适配。 |
| [`platform/`](platform/) | 文件 I/O、媒体探测与上传下载、平台安全存储适配。后台任务由 `runtime/executor.rs` 提供。 |

## 从入口到提交

- **发送** `MessageSendUseCase::submit` 准备消息，再交给可靠队列。队列调用 `OutgoingSendStore::enqueue_send` 提交乐观消息、会话摘要和待发记录。确认处理用 `complete_send` 提交消息终态及待发清理，随后发布发送确认事件。实现见 [发送用例](../application/commands/message/send/mod.rs)、[可靠队列](../runtime/reliable_queue/actor/mod.rs)及[确认处理](../runtime/reliable_queue/actor/confirmation.rs)。
- **同步** 会话调度经协议适配器发请求。入站数据经过 wire 转换后由同步用例应用到本地仓储。游标推进和事件发布由应用用例按提交结果决定。实现见 [同步适配器](../runtime/sync/adapter/mod.rs)和[事件应用](../application/commands/sync/apply/event_applier.rs)。
- **持久化** 领域声明消息、会话和原子提交端口，`StoreProvider` 是宿主接入的公开契约。原生 SQLite 和浏览器 IndexedDB 在各自适配器实现提交。内存实现与浏览器热状态共享消息和会话更新逻辑。实现见 [内存仓储](persistence/memory_im/mod.rs)、[SQLite](../../storage/sqlite-im/)和 [IndexedDB](../../storage/indexeddb/)。

## 协议解码基准

在引擎根目录显式运行私有解码基准。Criterion 保留 `protocol_codec/decode_data_packet` 测量名和字节吞吐口径。

```bash
cargo test --profile bench --lib benchmark_downlink_decoder -- --ignored --nocapture
```
