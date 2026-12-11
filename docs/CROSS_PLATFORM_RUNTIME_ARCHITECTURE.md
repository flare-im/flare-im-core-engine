# Core Engine 跨平台运行时

平台包装通过 Rust 客户端门面、生成的绑定契约以及宿主扩展契约接入。消息、会话与同步规则由 Core Engine 执行，宿主提供存储和平台媒体能力。

## 构建与账号准备

1. 应用通过 `IMClient::new` 或 `IMClient::builder` 建立设备句柄。Rust 嵌入方用 `IMClientBuilder::stores` 注入已打开的 `StoreProvider`，也可在 `prepare` 时由 `storage::AccountStoreOpener` 为目标账号打开存储。
2. `runtime/assembler` 根据 `SdkConfig` 和宿主输入选择适配器。宿主可以调用 `media_service` 注入完整媒体实现，或者用 `media_upload` 安装上传实现及可选媒体预处理。缺省路径由 Core 选择平台媒体适配器。
3. `prepare` 打开账号会话和本地读写能力。`connect` 建立链路并恢复发送。`disconnect` 保留本地会话与离线待发，`logout` 撤销账号代际和凭据。

| 宿主能力 | 契约 |
| --- | --- |
| 原生 SQLite | `storage/sqlite` 提供 `sqlite()`、`encrypted_sqlite` 与 `SqliteAccountStore::open_with_config`。加密密钥通过宿主的 `SecureKeyStore` 获取。 |
| Web IndexedDB | `storage/indexeddb` 通过宿主绑定完成事务。`storage::cache` 提供共享热缓存、恢复接口和事务成功后的投影更新。 |
| 自定义存储 | 实现 `storage` 中的仓储端口，并通过 `StoreProvider` 和 `AccountStoreOpener` 接入。 |
| 自定义媒体 | 实现 `spi` 中的媒体上传或处理契约，或者注入完整媒体服务。绑定可注入 `MediaHost` 处理宿主文件与 UI 交互。 |
| 通用 HTTP | `IMClient::service_http` 返回 `ServiceHttp`，通过受控路由发起请求并管理传输。 |
| 插件私有文件 | Rust 宿主使用 `IMClient::set_plugin_file_route(service_http, route_id)` 绑定可信路由。Core 在每次传输时解析当前路由地址，校验预签名 URL 的源。 |
| 自定义消息与实时包 | 在 `spi` 中安装 `ContentCodec`、`RealtimePacketHandler` 和中间件。 |

## 媒体与存储调用链

```text
MessageApi -> MessageSendUseCase -> MediaServicePort -> 结构化媒体消息 -> 可靠队列
IMClient::prepare -> AccountStoreOpener -> StoreProvider -> 领域仓储端口
StoreProvider -> SQLite / IndexedDB / 内存适配器
```

原生文件、Web Blob 与宿主 URI 的处理由媒体适配器承担。上传结果使用 `file_id`、`mime_type`、`size` 等类型化字段，应用用例再写入发件箱。IndexedDB 先提交宿主事务，再发布缓存变更。设备级适配器配置在账号重建时保留，旧账号句柄受到会话代际校验。

[源码目录与依赖](../src/README.md) · [存储接入](../storage/README.md) · [基础设施](../src/infrastructure/README.md)


客户端用 `SessionEvents` 订阅当前账号。登录回调在建连前收到这个订阅句柄与该账号的 `MessageApi`。存储通过 `AccountStoreOpener` 或 `StoreProvider` 注入，宿主在自己实现的存储边界安排备份和验证。SQLite 打开账号库时先恢复历史投影，业务查询只读。
