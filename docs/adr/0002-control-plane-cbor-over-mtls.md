# ADR-002 · 对等控制面采用长度前缀确定性 CBOR over mTLS 1.3

> **[历史归档 · 已由 ADR-0003 取代]** 本 ADR 已由 [ADR-0003](0003-radical-simplicity-no-keys-no-admin.md) 取代，现行局域网通信采用无密钥 HTTP/JSON 直连与显式协议版本协商。

**状态：已接受（修订 [ADR-001](0001-key-decisions.md#adr-001--托管-syncthing只复制密文不可变对象) 控制面传输协议）**  
**相关文档：**[架构决策记录](0001-key-decisions.md) · [设备互联与四端适配](../architecture/04-networking-and-devices.md) · [系统总览](../architecture/01-system-overview.md)

> 说明：本文件以独立演进 ADR（文件 `0002`）记录对 ADR-001 控制面传输协议的修订，不影响既有架构边界与五 Crate 划分；仅代表协议与代码层定版决策，不替代四端实机联调与性能验收结论。

## 背景

[ADR-001](0001-key-decisions.md#adr-001--托管-syncthing只复制密文不可变对象) 与[设备互联规范](../architecture/04-networking-and-devices.md)原先选用 `gRPC/HTTP2 over TLS 1.3` 作为局域网对等控制面。

在 Rust 跨四端（macOS / Windows / Linux / Android Termux）轻量化实施过程中，`gRPC/HTTP2` 方案暴露出以下工程代价：

- 引入 `tonic` / `prost` 与外部 `protoc` 编译器增加了前置工具链依赖与跨平台交叉编译复杂度（尤其在 Windows 与 Android NDK / Termux 环境下）。
- HTTP/2 协议栈与代码生成产物扩大了核心二进制体积与依赖审计面，而控制面实际仅承载低频、短报文的状态探测、水位同步、交接授权与撤权通知。
- `crates/loom-crypto` 已基于 `ciborium` 内置了严格遵循 RFC 8949 核心确定性编码（Core Deterministic Encoding）的编解码与域隔离签名字节层（`cbor` 模块），可直接服务于网络线协议。

## 决策

对等控制面放弃 `gRPC/HTTP2`，改用**长度前缀确定性 CBOR over 双向 SPKI 公钥钉扎 TLS 1.3 TCP**，在 `crates/loom-net` 中直接基于 `rustls`、`tokio-rustls` 与 `ciborium`（经 `loom_crypto::cbor`）实现，消除外部 `protoc` 依赖。具体协议契约固定如下：

1. **线格式与确定性编码：**
   - 每帧采用 4 字节大端无符号长度前缀（`u32`）加确定性 CBOR 负载，单帧上限为 `MAX_FRAME_BYTES`（64 KiB），拒绝 0 长度帧。
   - 编解码强制使用 `loom_crypto::cbor` 的 RFC 8949 核心确定性规则与精确回环校验（`from_slice_exact`），拒绝非规范整数/浮点、重复键、未定义长度容器或尾随字节。
   - 消息结构使用 `#[serde(deny_unknown_fields)]`，并在握手首包 `ControlMessage::Hello { version }` 显式核验协议版本。
2. **双向 SPKI 公钥钉扎与 TLS 1.3 约束：**
   - 传输层限定仅使用 TLS 1.3 TCP；两端使用自签名 Ed25519 证书的 SHA-256 SubjectPublicKeyInfo 指纹（`SpkiPin`）与经设备密钥签名的 `TlsKeyBinding` 完成双向认证，由 `PinRegistry` 校验密钥时期与实时吊销状态。
   - 强制禁用 0-RTT 与会话恢复：客户端关闭会话恢复、early data 与 SNI（`Resumption::disabled()`、`enable_early_data = false`、`enable_sni = false`），服务端将 `max_early_data_size` 与 `send_tls13_tickets` 均设为 `0`。
   - 握手后通过 TLS Exporter 导出会话绑定摘要，并将控制连接绑定到 `ConnectivityPolicy` 与 `RouteVerifier` 的接口、端口和路由检查。
3. **ALPN 协议隔离：**
   - 已配对对等控制面使用独立 ALPN 标识 `agentloom-control/1`。
   - 未配对设备的短时登记子协议隔离使用独立监听与 ALPN 标识 `agentloom-enrollment/1`，不与已配对控制面混用通道或权限。
4. **状态变更幂等性与断线恢复：**
   - 所有状态变更请求（`SyncWatermarks`、`RequestObjects`、`PrepareHandoff`、`ReleaseWrite`、`GrantWrite`、`PolicySync`、`RevocationNotice`）必须携带非空 `operation_id`（UUID）。
   - 服务端通过 `OperationJournal` 预写并持久化 `(DeviceId, operation_id)` 与域隔离确定性 CBOR 请求摘要（`operation_fingerprint`），断线重连后可安全重放最终应答（`Applied` / `Denied`），并在参数不一致或处理中分别返回 `Conflict` / `Pending`。

## 理由

- **统一编码与签名语义：**与 `crates/loom-crypto` 共用同一套确定性 CBOR 序列化与域分隔哈希/签名规则，消除 Protobuf 与本地签名对象之间二次转换带来的结构歧义与维护负担。
- **零外部编译依赖：**仅依赖纯 Rust Crate，无需在四端开发环境与 CI 中安装、对齐 `protoc`，简化 Android Termux / NDK 等目标平台的构建链路并减少依赖体积。
- **保留全部安全与网络不变量：**
  - 双向 SPKI 公钥钉扎与吊销后即时断连语义保持不变；
  - TLS 1.3 强制禁 0-RTT 防止重放；
  - 坚持使用 TCP，避免企业 Wi-Fi 与防火墙常见的 UDP 阻断与额外穿透复杂度；
  - 大对象复制继续完全交由托管 Syncthing Sidecar 独立数据面承担，控制面不代传大对象。

## 权衡与后果

- **放弃 gRPC 生态工具链：**不再获得 `.proto` 多语言自动代码生成以及通用 HTTP/2 代理中间件（如反向代理或 gRPC 调试器）的开箱互操作能力；协议变更需通过显式版本号、严格结构校验与集成测试维护。
- **保留可扩展抽象边界：**`crates/loom-net` 通过 `TransportProvider` 与 `ControlProvider`（及 `AuthenticatedControl`）隔离传输细节与上层业务。未来若确需第三方或跨语言程序接入控制面，可在此抽象下新增适配器，而不修改 `loom-core` 的写权、同步或接力语义。
- **当前网络与配对依赖实现边界（如实记录）：**
  - **服务发现（`mdns-sd` 0.13）：**在默认严格 LAN 模式（`ConnectivityPolicy::strict_lan() == true`）下，`MdnsDiscovery` 采用 fail-closed 策略拒绝启动，仅使用管理员显式批准的数值型静态端点（`StaticDiscovery`）作为发现兜底；仅在显式关闭严格 LAN 且同时满足单接口绑定、预批准目的地址、路由校验与匿名随机 TXT 广告时，才允许启用 `mdns-sd` 0.13。
  - **短码配对（`spake2` 0.4）：**无摄像头配对采用 `spake2` 0.4（`Ed25519Group`）提供的真实 PAKE 加密原语并校验接收椭圆曲线点的规范编码、非单位元与无挠子群属性；鉴于其并非经独立审计的标准化 RFC 9382 实现，当前在域隔离标识（`agentloom/pairing/spake2-0.4-edwards25519-legacy/v1` / `Spake2Legacy`）下使用，并在 `PairingWindow` 中强制 120–300 秒短窗期限、在线防猜限流（最多 5 次尝试）、双向 SPKI 绑定及最终人类显式确认。
