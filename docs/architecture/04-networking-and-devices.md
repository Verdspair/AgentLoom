# 04 · 设备互联、跨网边界与四端适配

> **现行修订说明**：网络传输已按 [ADR-0003](../adr/0003-radical-simplicity-no-keys-no-admin.md) 简化为无密钥局域网 HTTP/JSON 直连与可选 mDNS 发现（详见文末「同版本即装即通与跨版本兼容」章节）；早期 Syncthing/mTLS 拓扑图仅作历史背景参考。

**状态：已按 ADR-0003 与 LWW 策略同步实现并通过 macOS / Windows 11 双端实机验证（下文第 1–8 节历史 mTLS/Syncthing 原稿仅作演进参考，现行实现以文末章节为准）**  
**相关规范：**[同步与适配](02-sync-and-adapters.md) · [安全与管理员密钥](03-security-and-admin-key.md) · [相关 ADR](../adr/0001-key-decisions.md)

## 1. 默认拓扑：只在获准的局域网运行

AgentLoom 默认不需要公网账号、公共发现、打洞、中继、中心 CA 或新增 VPN/TUN 网卡。两端分别运行 `loom daemon`；控制面和数据面是两条独立可诊断的链路。网络不可用时，本地捕获和分支继续工作，不回落公网。严格 LAN 的边界是本机**明确批准的网络、接口、地址和端口**，不是「任意私有地址」或「与上次同名的 Wi-Fi」。

```mermaid
flowchart LR
    subgraph A[设备 A]
        UA[本机 CLI / 管理台] <-->|本机 IPC| DA[loom daemon A]
        DA <-->|专用对象目录与本机受限管理接口| SA[托管 Syncthing A]
    end
    subgraph B[设备 B]
        UB[本机 CLI / 管理台] <-->|本机 IPC| DB[loom daemon B]
        DB <-->|专用对象目录与本机受限管理接口| SB[托管 Syncthing B]
    end
    DNS[Bonjour / Avahi DNS-SD<br/>静态 IP 或内网域名兜底]
    DNS -.->|只给地址提示| DA
    DNS -.->|只给地址提示| DB
    DA <-->|gRPC · TLS 1.3 双向公钥钉扎| DB
    SA <-->|BEP · 仅密文不可变对象| SB
    SA <-->|可选 LAN 镜像| N[(常开主机 / NAS 密文仓)]
    SB <-->|可选 LAN 镜像| N
```

| 面 | 定版契约 |
|---|---|
| 发现 | 使用 Bonjour / Avahi 或平台等价的 DNS-SD，mDNS 只在批准链路上使用；它只提供地址提示，不认证设备，不给访问权。广告最多包含协议版本、临时标识和必要能力位，不含项目、路径、用户名或 Agent 活动。组播不可用时输入静态 IP、DHCP 保留地址或内网域名；示例：`192.0.2.10`（文档专用地址）或 `loom-a.home.arpa`。内网名用批准的解析器解析，结果再次校验。 |
| 控制 | 对等 `gRPC/HTTP2` 走 TCP 和 TLS 1.3，认证双方持有的已配对公钥（SPKI pin）。只承载必要的在线状态、接力、授权、撤权和签收，不代传大对象。状态变更禁用 0-RTT；幂等操作标识绑定身份、作用域和请求摘要，断线后可查询持久结果。心跳更旧只表示状态失效，不表示可以接管写权。 |
| 数据 | 启用对象复制的设备使用 AgentLoom 托管的隔离 Syncthing 实例；未启用复制不要求 Sidecar 常驻。BEP 优先使用 TCP；仅在网络策略批准且实测通过后启用 QUIC。同步目录中只放 daemon 生成的密文不可变对象，包括封存数据与封装的清单、版本记录；不直接共享 Agent 目录、临时文件、运行数据库、本地派生索引或明文密钥。Sidecar 既不解密，也不授予业务权限。 |
| 管理 | `loom daemon` 的管理 API 默认只监听本机 IPC；对等 gRPC 不是管理 API。Syncthing REST 若需使用，只绑定本机回环，凭据和状态目录仅 daemon 及当前服务身份可读，浏览器和对等端拿不到密钥。托管实例不接管用户已有的 Syncthing 配置。 |

对象经 Sidecar 抵达本机 staging 后，daemon 先查工作区授权、来源签名、摘要、解密完整性和依赖闭包，再允许索引、预览或提交。Sidecar 的连接、传输完成、密文仓持久签收、本机闭包可用、接力写权和原生应用成功彼此独立。控制面用独立连接和队列；拥塞时限制对象复制，优先处理撤权、交接与必要探活。

严格 LAN 只绑定允许的接口/地址，使用显式批准的 Sidecar 对端地址和共享目录，关闭动态地址、Syncthing 自带发现、公共中继、全球发现、NAT 穿透、UPnP/STUN、遥测和自动联网更新，并核对锁定版本的默认监听是否展开放宽。可用地址变更只由已授权的发现、连接和本地配置更新；没有符合策略的地址就停用该路径。客户端不将 `.local` 交给公共解析器，不从 LAN 路径继承 HTTP 代理环境或 PAC。发行验收检查实际目的地址：仅验证配置读回，不算无公网流量的证据。

## 2. 设备身份、30 秒零信任配对与吊销

### 身份分层

| 身份 | 信任和用途 |
|---|---|
| AgentLoom DeviceID | 每个安装实例生成独立 Ed25519 设备密钥。稳定 ID 由带版本和命名空间的 Ed25519 公钥摘要派生，与 IP、机名或 Syncthing 无关。设备钥在本机保护，不复制到其他设备，不使用管理员主钥代替。 |
| TLS SPKI | 设备凭证用 TLS 1.3 持钥证明确认。若 TLS 钥与设备签名钥分开，设备身份签署用途、密钥时期和 SPKI 绑定；握手仍须验证用途、有效期及持钥证明。地址变化不改变设备身份。未知、轮换未授权或不匹配的 pin 必须拒绝；不得关闭证书校验作为排障。 |
| Syncthing DeviceID | 为 Sidecar 证书摘要生成的独立 ID。在已钉扎的控制通道交换、签署和批准 AgentLoom DeviceID ↔ Syncthing DeviceID 绑定，附钥匙时期和授权工作区；BEP 握手验证实际证书。禁用 introducer 和自动接收目录。 |
| 管理员与工作区 | 人类管理员的主密钥体系不等于设备配对。24 词 BIP-39 助记词经 HKDF 按用途派生 Ed25519/X25519 主密钥；口令经 Argon2id 派生封装钥，认证加密的 `admin-vault.enc` 按版本封装为不可变密文，在已配对信任网格全网同步。主力机首次输密并选择信任本机后，使用原生 OS 钥匙串日常解锁；仅认可当前策略签认的密库修订，复制密库不授予解锁权。每工作区另由 RBAC（Owner / Member / Viewer / Blind Vault）授权。Blind Vault 只储运密文，没有内容解密、管理或写入 Agent 的权力。 |

### 配对流程

**30 秒是正常 LAN、两端可操作时的体验目标，不以绕过确认换速度。**

1. Owner 或具有明确邀约权限的本机管理员打开短时邀请，选定工作区和角色。二维码包含协议版本、邀请 ID、到期、地址提示、邀请方完整 SPKI 指纹，以及 **128 位密码学安全的一次性随机能力**。邀请能力不进入 mDNS、日志、普通 URL、通知或遥测。
2. 新设备扫码后只向批准候选拨号，用 QR 中的 pin 验邀请端。未配对会话只允许登记子协议。新设备证明持有自己的 Ed25519 钥，提交 TLS 公钥绑定；邀请在此握手会话中原子兑换，绑定双方身份和请求作用域。邀请方本机确认显示的目标指纹和所授角色。过期、重放、并发重复兑换或身份不符一律拒绝；确认没完成就不授予访问权。
3. 无摄像头时用经审查的 **SPAKE2（RFC 9382）** 实现，以短时带外口令建立并确认密钥；把双方角色、设备与 TLS 公钥、会话和邀请 ID 绑定到协议确认，限制在线尝试，仍需真人批准。没有合格实现时仅提供扫码或经可信带外渠道核对完整指纹，不降级成裸短码或信任首次见到的证书。
4. 双方存下有效 pin 和签署的成员记录，用已配对的双向 TLS 再次握手，之后才能启用相应 Sidecar 共享。UI 分别显示「设备已配对」「工作区已加入」「数据面已连通」，不把任一步冒充完整配对。

### 吊销与断连

Owner 发布签名的成员更新及单调递增的授权时期。收到后先验证并持久接纳新策略，再阻断受影响作用域的新读写和交接，使旧授权不可在会话恢复中复用；移除该工作区的文件夹共享与仓凭据，更换未来对象密钥和 age/SOPS 接收者。整台设备吊销还须断开控制与 BEP 连接、停用相应 TLS pin、会话恢复和 Sidecar 对端绑定；仍参加其他工作区的设备只撤相应作用域。新连接和排队操作都检查当前成员时期，未知或过期的写入不自动进入正常历史，可隔离供人工检查。正常轮换验证旧新持钥证明；怀疑旧钥泄露时，须由剩余可信 Owner 重新批准。

离线设备只能在收到撤权后执行新策略；已分发的旧密文和已经解密的内容不可追回。任何撤权、断线或心跳超时都不是第三方进程已停止写入的证据。平台登录态（如会话凭据、登录 Cookie、刷新令牌和私有钥匙串内容）始终硬拦截；项目 `.env` 和 MCP Key 是不同种类，仅管理员逐设备勾选后通过 age/SOPS 同步。工作区角色、配对成功和 NAS 运维权限都不自动增加密钥接收者。

## 3. 离线、自动追平与常开密文仓

| 时刻 | 产品行为 |
|---|---|
| 离家或断网 | 本机继续捕获、加密并持久记录待发对象。若无法证实远端已释放当前写权，不接管远端的原生工作副本；仍可在自己的离线分支继续。合盖只尽力封存本地队列和推送既有对象，**绝不自动释放活跃写权**。 |
| 回到批准的 LAN | 重新发现、重新钉扎认证，按最后确认水位自动补齐缺失对象。未并发时推进已有历史；离线期间双方分别写入时，自动保留两个分叉，不按时间戳覆盖、不做 SQLite 行级双向合并。未核验完整的闭包不应用。 |
| 应用到目标 | 受支持的目标未运行，校验通过并静默生成写前 Rollback 快照后自动生效；默认保留最近 10 份。目标运行中则静默排队，退出后重新检查进程与写屏障，再生成快照并自动应用。正好再次被启动或无法证实写入已停，继续等而不是强杀或覆盖。分叉照常保留，不能把自动应用理解成静默选择分叉或写入运行中的 Agent。 |

可选常开家庭主机或 NAS 优先运行 **Syncthing 密文镜像节点**，使用按发布来源隔离的目录和显式成员关系，验证收件配置可再分发已镜像的不可变对象；默认看作 Blind Vault。A 离线后，B 只能取到 A 离线前已到仓的对象。需要证明持久副本时，仅在仓端实际验证摘要及落盘后接受签收；裸 Sidecar 的完成度不是持久签收。工作区 Owner 通过有效策略设定首任写权；之后只由当前持有者在耐久释放后向唯一目标签发交接许可。仓节点不签发许可，也不取代目标本机核验。只转发实时连接的 relay 不存对象，不能解决两端不同时在线的问题。

已有 WebDAV 或仍在维护的 S3 兼容仓可作为显式配置的异步密文后端。上传不可变对象后才提交可发现的清单；资格验证须证明条件写、版本或原子提交满足要求，否则不使用共享可变清单。对象存储凭据按工作区最小授权，仓端不持有解密钥。**MinIO CE 已于 2026-04-25 归档，排除选型，不打包、不新增、不推荐作为部署方案**；支持 S3 协议不等于选用 MinIO CE。

## 4. 真实网络诊断与最小回退

固定自检顺序：**本机授权策略 → 发现或静态候选 → DNS/FakeIP → 有效路由和出口接口 → TCP/可选 UDP → TLS pin → 工作区授权 → Sidecar 和业务签收**。只探已配置或已配对的目的地，不扫子网。每步给出观察时间和证据，区分「已检测、疑似、未知」。控制成功不把数据面标为可用；超时不证明远端离线或写权释放。只在本机显示最少诊断信息；无诊断包导出功能。

| 症状 | 定位与最小处理 |
|---|---|
| Clash、FlClash / Mihomo、Surge TUN + FakeIP | 不创建第二张 TUN，也不自动关闭或改写已有规则。对比获准内网解析器或 mDNS 的真实地址、应用实际采用地址、路由和握手；识别已配置的 FakeIP 前缀，但不凭一个范围认定拦截。`DIRECT` 规则不等于不被 TUN 接管。对于用户自管代理，按实际版本分别检查 DNS 例外（如 Mihomo `fake-ip-filter`、Surge `always-real-ip`）和 TUN 路由排除（如 `route-exclude-address`、`tun-excluded-routes`），只建议获准的确切域、地址或最小必要前缀，涉及防火墙时再限制端口和接口。不开放整段私网，不修改订阅，不绕过组织策略；网管不允许则离线等待。 |
| 多网卡、雷电桥接 | 按网络世代记录候选源/目标、接口、计费与 IPv6 scope；链路本地 IPv6 使用当前设备的本机接口索引。雷电直连优先用不重叠的专用网段，不设默认网关。硬过滤未批准路径，控制面优先实测稳定、低 RTT 的连接，数据面优先实际可用吞吐；有线、雷电和 Wi-Fi 不按标称带宽封死排序。源地址绑定不是出口证明；以实际路由和连接观测核验。Sidecar 不支持约束或无法证实时显示未知或退回可验证候选，不能承诺带宽聚合。使用滞回防止反复切换，恢复时续传。 |
| AP 客户端隔离 / 跨 VLAN | mDNS 通常不跨 VLAN。已有允许的 L3 路由时用静态地址、内网 DNS 或经网管限定的 DNS-SD。静态地址不能穿透 AP 隔离；两端都能访问的获准有线 Anchor 可负责数据存转，不给 VLAN 开通全网转发。禁止对等通信且没有获准路径时进入离线队列。 |
| 防火墙 / UDP 被阻断 | 使用稳定签名路径与部署中固定的高端口；只建议给当前程序、正确 LAN 网络配置、协议和最小网段的准入。控制使用 TCP，数据 QUIC 失败可回已批准的 BEP TCP；不能自动开放公网端口、改网络类别或关闭防火墙。企业规则由管理员批准。 |
| 休眠、漫游、换 IP 或 DNS | 地址/接口变化即淘汰旧候选，重新应用策略、重新发现、再次握手并更新 Sidecar 地址。失败指数退避加抖动，按原操作标识和业务确认水位恢复。只有被批准的地址可自动重连；未知 Wi-Fi、计费链接或 VPN 状态默认不扩权。合盖和唤醒不改变写权。 |

严格 LAN 的自动回退仅为「已批准的同链路直连 → 已批准的 L3 静态直连 → 已批准的 LAN 密文仓（只承担数据存转）」。若控制链仍不可达，接力等需要实时授权的动作保持等待。代理冲突无法安全解决则离线；公网、公共 relay 或外部对象仓不在默认候选列表。

## 5. `TransportProvider`：允许增加路径，不改上层语义

`loom-net` 在实现前固定以下能力边界。`loom-core` 继续负责对象、工作区授权、接力、回滚和确认语义；传输实现不接管这些决策。静态和发现只是路径来源，不是认证来源。

| 组件 | 只负责什么 |
|---|---|
| `DiscoverySource` | 输出含地址、来源、观测接口、到期和能力提示的候选。首版使用 LAN DNS-SD 和静态端点；后续可接已批准的 Overlay 或私有发现。 |
| `ControlProvider` | 提供经认证的连接、状态订阅和实际路径观察。首版 TLS 1.3 钉扎的 gRPC；协议上层只见设备身份和业务信封，不依赖具体 socket 或 relay。 |
| `DataProvider` | 发布和接收按工作区、来源和清单标识的不可变密文闭包；声明是否支持镜像、按对象拉取、异步仓和可证明的持久签收。不声称 Sidecar 镜像支持任意单对象拉取，也不把 HTTP 2xx 或 relay ACK 当业务签收。 |
| `ConnectivityPolicy` | 本机策略统一收口：设备和工作区允许、目的地址和源接口批准、传输种类和端口允许，才监听、拨号或发布；路径证据不足标未知，不升级连接范围。 |

- **现有 Overlay：**可复用已批准的 Tailscale、与 Tailscale 客户端配套的 Headscale、EasyTier 或 WireGuard。它们只提供路由或地址候选，不取代应用层配对、工作区 RBAC 或数据密钥。AgentLoom 不代装驱动、不接管默认路由或 DNS，不把任何整个 overlay 地址段视为已授权。按设备和工作区显式打开跨网配置。
- **在线与异步分别接入：**私有 `iroh-relay` 面向同时在线的设备，须用对应的 iroh 控制或数据 Provider，不是将现有 gRPC 直接发给 relay。已有 S3/WebDAV 面向异步密文存转，不提供 Presence 或写权。启用前独立验证出口、可达性与运营边界，且统一受策略限制。
- **单进程 `iroh` 是条件评估，不是首版双栈。** 若合格样本多次突破整栈资源预算、按 checkpoint 精确取回成为必要，或经授权的跨网使用变成主要需求，再比较 `iroh` / `iroh-blobs` 内嵌方案。必须在身份绑定、严格 LAN 零意外外联、对象和签收互换、断线恢复、四端资源与升级回退上过闸，才考虑替换 Sidecar。私有 relay 和公共查找不能默认启用。同一工作区流按单一有效发布路径切换，核对确认水位，不长期双写。

## 6. 四端适配

| 平台 | 定版适配与发布条件 |
|---|---|
| **macOS** | 常驻使用签名的用户级 helper／`SMAppService`，不用提权来规避 TCC。局域网、获准读源和入站防火墙分别检查；按系统版本在负责的签名 bundle 声明本地网络用途和 Bonjour 服务。首次触发权限由可见用户动作解释；不默认要求全磁盘访问。使用 macOS Keychain。合盖与唤醒只刷新 watcher、连接和待发队列。用正式签名安装版验收，不用终端有权访问替代应用实际权限。 |
| **Windows** | 管理 API 使用仅允许本机并限定用户/服务身份的 Named Pipe。借 Restart Manager 识别相关占用，结合进程退出和重新检查共享锁确认空闲；不通过 Restart Manager 自动关停或重启第三方 Agent。退出后按队列自动应用。签名发布物声明长路径支持，系统策略不满足就明确降级；正确处理 UNC、大小写碰撞、重解析点及路径逃逸，不以启用长路径代替边界检查。密钥用 Windows Credential Manager。WSL2 作为独立 Linux 子节点配对、使用独立状态和钥；通过获准静态端点处理 VM 地址变化，不由宿主与 WSL 双写 Linux 工作目录，WSL 的 Linux 文件优先留在发行版内，而非把 `/mnt/c` 当同等文件语义。 |
| **Linux** | 桌面托盘优先 SNI / AppIndicator；没有托盘宿主仍可用 CLI，本机 WebUI 可按需启用并认证。`inotify` 只监视已批准目录，溢出或 `ENOSPC` 时合并事件并定向重扫；不默认改内核参数。desktop 使用 `systemd --user`，无头设备用最小权限服务账户和受限 Unix socket；Secret Service 不可用时保持 vault 锁定或走明确的本机解锁路径，不回落为明文。 |
| **Android** | Tauri 2 单 APK 总控台与 Termux CLI Agent 节点均纳入交付，详见下一节。两层独立沙箱、独立身份、按工作区单独授权；不把 APK 授权自动传给 Termux。 |

**Windows 本地测试安装隔离：**正式、测试、便携/开发使用独立安装目录和用户状态根；本地测试可用 `%LOCALAPPDATA%\AgentLoom-Test\bin` 和 `%LOCALAPPDATA%\AgentLoom-Test\state` 等模板。各自使用独立 Pipe 名、端口、注册项、Sidecar 配置、身份和合成工作区（例如 `D:\work\demo-app`）。不复用正式版 vault、目录、自动启动或防火墙规则；升级用测试制品与合成数据验收，卸载只处理自己的状态。发布测试用签名安装制品验证而非从开发目录启动后推定安装行为。

### Android Layer 1：Tauri 2 单 APK 总控台

- 用 Tauri 2 一键构建，交付一个签名 APK；安装使用 Android 的标准确认流程。采用桌面、Android 和认证 WebUI 共用的前端；Android 使用适合移动屏幕的进度、日报、接力和轻量文档操作。APK 不需要 Termux 才能作为移动总控台。接力允许确认、查看权限内材料和显式触发受管操作；手机不是默认常开仓，也不是任意 Agent 的原生运行时。
- 随身管理员可在扫码完成设备登记后执行明确获准的管理操作。远端管理在目标端必须额外启用受保护的管理通路，如按设备和角色授权的 mTLS 接入；默认不开远端管理。对等同步端口、配对 QR 与管理凭据不通用。无头管理可用 SSH 运行远端 `loom` 或转发受限管理入口，也可显式配置私有 Tailscale Serve（不是 Funnel）或 mTLS 管理桥；不直接发布管理 API、Sidecar REST 或 Agent 端口。所有管理行为由服务端再次授权，锁屏保密，远端连不上时只显示标明时效的本机缓存。
- Android Keystore 用于保护本机管理凭据和 vault 解封装材料；不假定所有设备都能把 Ed25519/X25519 私钥直接放进硬件，必要时用 Keystore 密钥包裹加密然后放在 APK 私有沙箱。文档仅限已授权工作区和用户通过系统选择器授予的文件；不给全盘或别的 App 数据库访问权。

### Android Layer 2：Termux 一条命令接入 `loom`

- 在受支持的 Termux 中，从官方发布入口复制一条安装/升级命令；它识别 ABI 和 Android API，自动拉取使用 Android NDK 交叉编译的单二进制 `loom`，用预置可信发布键验证签名清单及制品摘要，再原子安放到 Termux `$PREFIX/bin`。可信键和安装入口不能由待验证下载自证，未通过验证保留旧版；不采用将未经验证的网络脚本直接送入 shell 的方式。命令不请求 Root，也不改工作区；用户完成后续零信任配对和工作区授权。
- 复用约 **95% 的 Linux 路径**是共享代码目标，不是已有测量或完整兼容承诺。复用同一 Rust crates 和 `loom daemon` / `loom inspect` / `loom adapter` / `loom mcp` / `loom sync` 模式；替换 Android 特有的 libc/ABI、进程与 watcher、密钥和后台生命周期边界。Termux 内 CLI Agent 可同步已获准的会话材料、工作区并使用本地 MCP/通用接力。对象数据面继续使用同一托管 Sidecar 协议，发行包必须包含或可经同一可信安装流程拉取当前 ABI 的合格 Sidecar；`loom` 本体仍为单二进制。不发布未经 Android 验证的 sidecar 或暗中回落到另一种数据协议，有缺口须明确标为该 ABI 尚不满足完整同步发布条件。
- 非 Root 仅能访问 Termux 自有文件、显式授予的共享目录及用户主动导出的内容。不能偷读 APK 私有目录、其他 App 沙箱、平台登录态或 Layer 1 的 Keystore；不能把 Android 公共存储当 POSIX 工作区。两层即使在同一手机也用授权的加密数据/控制通路交互，不能借共享目录交换主钥或绕过工作区授权。在 Termux 无合格原生安全存储桥接时，设备钥只在受限私有目录保存为加密材料并显式解锁，不缓存管理员解锁材料，不桥接或暴露 Layer 1 的凭据。

### Android 后台与发布验证

Layer 1 主要按需请求和刷新。可延期的 APK 任务受 WorkManager、Doze 与待机配额约束；用户发起的较长传输在 OS 允许时使用带可见通知的合规前台服务，按 Android 版本和 target SDK 验证 `dataSync` 类型、后台时限及禁止从启动广播拉起的边界；不能改用不相干的服务类型逃避系统约束。Termux 在用户批准的可运行窗口内同步；通知、唤醒锁和系统电池例外只能按需经用户同意使用，不能保证厂商 ROM、系统杀进程、强制停止或深度睡眠时持续在线。暂停或被杀之前尽力留下持久进度，恢复后以同一设备身份重连、按水位续传，绝不借此释放写权。真正连续可达用途交给常开主机/NAS。发布在四端实机验收签名启动、局域网权限、后台限制、断网续传与隔离，不以模拟器或一次成功连接替代正式资格验证。

## 7. 验收与资源预算

- **网络和信任：**四端正式安装制品、普通用户环境，覆盖 DNS-SD 和静态地址、IPv4/IPv6、VLAN、AP 隔离、多网卡、TUN/FakeIP、漫游和休眠。分别检查控制与数据连接实际源/目标，观察默认 LAN 冷启动和故障恢复期间无意外外联。验证陌生 pin、过期或重放邀请、吊销后旧连接和新读写均拒绝。30 秒目标按进入扫码界面到双向认证和角色确认计时；大对象同步不计入配对时钟。
- **可靠性：**掉线/关机前后分别注入部分对象到达、合格持久签收、未接管三种状态；测 NAS 空间不足、重启与旧清单重放。验证同一交接重试不重授、运行中排队直到安全退出、双端离线写保留双分叉。Android 按 ABI、OS/厂商限制和后台/前台场景单独验收，不套桌面常驻结论。
- **桌面/无头稳定空闲预算（工程靶值，待三端实测，非实测声明）：**关窗销毁 WebView、两工作区约 10K 文件、两个对等端，初次同步完成后观测十分钟。以每个 OS 可重复的私有驻留指标或 PSS 汇总，并补报 RSS。**Core Daemon** 私有常驻内存目标 **< 40 MiB**（理想约 **25–40 MiB**，验收上限 **< 64 MiB**），空闲平均 CPU **< 0.5%** 单核等效。**含托管 Syncthing Sidecar 的整栈**单独验收，总私有常驻内存目标 **< 200 MiB**，整栈空闲平均 CPU **< 1%** 单核等效。报告 Core、Sidecar 以及额外的托盘、WebView、已有 Overlay 各自占用；实际启动的 AgentLoom 组件不能漏算整栈。GUI 打开、初扫和大流同步另报峰值、业务控制 p95 与磁盘、水位；移动端另报唤醒、前后台和电池。不以 Core 达标冒充整栈达标。

## 8. 核对资料

- 协议：[DNS-SD RFC 6763](https://www.rfc-editor.org/rfc/rfc6763) · [TLS 1.3 RFC 8446](https://www.rfc-editor.org/rfc/rfc8446) · [SPAKE2 RFC 9382](https://www.rfc-editor.org/rfc/rfc9382) · [Syncthing BEP](https://docs.syncthing.net/specs/bep-v1.html) · [Syncthing Device IDs](https://docs.syncthing.net/dev/device-ids.html)。
- 实际网络：[Mihomo TUN](https://wiki.metacubex.one/en/config/inbound/tun/) · [Mihomo DNS](https://wiki.metacubex.one/en/config/dns/) · [Surge Enhanced Mode](https://manual.nssurge.com/features/enhanced-mode.html) · [Surge DNS](https://manual.nssurge.com/dns/advanced.html)。
- 平台：[Apple 本地网络隐私](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy) · [Windows Restart Manager](https://learn.microsoft.com/en-us/windows/win32/rstmgr/restart-manager-portal) · [Android 前台服务时限](https://developer.android.com/develop/background-work/services/fgs/timeout) · [Android Keystore](https://developer.android.com/privacy-and-security/keystore) · [Termux](https://github.com/termux/termux-app)。


## 同版本即装即通与跨版本兼容

### 1. 同版本开箱即互通
- 桌面启动器（macOS / Windows / Linux）启动内置 `loom` Sidecar 时默认启用：
  - `--bind 0.0.0.0:18790`（局域网直接可连）；
  - `--enable-mdns`（同子网 Wi-Fi 下通过 `_agentloom._tcp.local.` 自动发现，携带 `id`/`ver`/`v` TXT 记录并在发现列表里自动过滤本机与 FakeIP）；
  - `--enable-webui`（Release 打包启用 `embed-webui` 特性内嵌 `apps/web-console/dist`，手机/平板/其他电脑浏览器直访 `http://<本机局域网IP>:18790` 零安装可用）；
  - `--device-name <本机主机名>` 与 `--sync-interval-secs 30`（支持在「设置 → 常规」动态切换 30 秒 / 5 分钟 / 仅手动）。
- `loom-net::lan_ip` 自动枚举本机网卡并过滤回环（`127.0.0.0/8`）、链路本地（`169.254.0.0/16`）与 Clash/Mihomo FakeIP（`198.18.0.0/15`），优先输出私有局域网 IPv4 作为可一键复制的真实局域网地址。
- 用户粘贴 `192.0.2.10:18790` 或 `http://192.0.2.10:18790` 均可自动规范化；单向发起连接即在一次同步周期内完成双向 Push + Pull，跨子网家庭路由同样直接可用。

### 2. 跨版本向前与向后兼容
- `/api/v1/peer/info` 与请求头（`X-AgentLoom-Protocol`、`X-AgentLoom-Version`）显式通告 `protocolVersion`、`minCompatibleProtocol`、`maxCompatibleProtocol`、`capabilities` 与 `policyDigest`（用于平时 0 额外请求的 LWW 策略变更感知）。
- 所有在线传输与本地状态 JSON 模型（`PeerInfo`、`SyncBundle`、`PeerConfig` 等）不使用 `deny_unknown_fields`，所有新增字段均带 `#[serde(default)]`：
  - 旧版本访问新版本时自动忽略未知扩展字段；
  - 新版本访问旧版本时对缺省字段平滑回退到协议 v1 默认值；
  - 当协议区间有交集时自动按最高共同协议互通（界面标注「兼容」）；仅当主协议区间无交集时清晰提示版本不兼容并安全跳过该节点，不影响其他设备同步。


### 3. 去中心化多跳同步（Gossip）、`SyncRoute` LWW 复制与非对称 NAT 目录推送
- 所有节点地位完全平等，不依赖中心协调器或云端账号。
- 对等同步列表同时汇总本地 `outbox/` 与已校验入库的 `inbox/` 同步包，支持 `A ↔ B ↔ C` 多跳接力扩散；受 `PairSyncPolicy`（设备对暂停/恢复与 `relayEnabled` 中转开关）、`MeshPolicyStore` 中的以 AI 应用为中心 **`SyncRoute`**（支持一对多扇出、同设备跨应用路线、软删除墓碑与 `LwwStamp`）以及 `materialized-ledger.json` 防回环账本保护。
- `/api/v1/routes`（支持 `GET /api/v1/routes?refresh=true` 按需并发拉取对等端 `/api/v1/peer/catalog-summary` 刷新远端目录缓存）与 `/api/v1/routes/{id}` 提供路线增删改查、目标 `new_dir` 目录创建与路线驱动补发回放；`MeshPolicyStore`（含 `pair_policies`、`adapter_scopes` 与 `sync_routes`）经 `PeerInfo.policyDigest` 触发增量比对，通过 `/api/v1/peer/policies` 实现全网 LWW 自动收敛，并结合 `/api/v1/peer/catalog-summary` 实现按需预过滤。
- **非对称双层 NAT 入站目录推送与非阻塞策略同步**：在二级路由等单向可达场景下，出站端除同步周期通过 `pushed_catalog_digest` 检测变化后调用 `POST /api/v1/peer/catalog-summary` 推送本机目录摘要外，在适配器保存、范围更新或删除时还会立即触发 `push_catalog_summary_to_peers`（与 `push_mesh_policies_to_peers` 一并向出站节点短超时推送、向仅入站节点执行非阻塞后台投递，不拖慢控制面响应）；被连端写入 `remote_catalog_cache` 并为 180 秒 TTL 内的入站活跃节点直接返回实时目录，且当远端目录发生变化时发布 `ConfigChanged` 事件经 WebSocket 广播，驱动对等端实时刷新。


### 4. 零 SSH 互联、入站感知与零手敲上手体验
- 设备互联完全基于内置 mDNS（UDP `5353`）、UDP 局域网广播（UDP `18791`）与局域网 HTTP/JSON（TCP `18790`），不依赖 SSH、云账号或第三方中转。
- 新设备首页空状态自动执行一次静默三层局域网发现（`POST /api/v1/peers/discover`），附近设备直接提供「一键连接」。`POST /api/v1/peers`、`POST /api/v1/peers/discover` 与 `POST /api/v1/network/diagnose` 均具备**入站通道感知能力**：识别到活跃 `inbound_peers` 时直接标为在线，发现列表附带入站节点，网络诊断补充 `Inbound Bidirectional Channel` 说明无需反向 TCP 直连即可双向同步。
- 对等节点暴露 `/api/v1/peer/adapter-templates`、`/api/v1/peer/policies` 与 `/api/v1/peer/catalog-summary`，支持对等脱敏规则一键复用，以及围绕「来源设备/AI 应用 → 目标设备/会话库或 AI 应用」的 `SyncRoute` 全网 LWW 自动同步与路线驱动自动落盘（含跨应用安全 UHL 接力、`ai_consolidate` 整理与 `new_dir` 自动建目录）。
- 「设备」页整合为精简单页结构（本机地址与「手机扫码」离线 SVG 二维码弹窗、连接与局域网发现、每设备卡片展示共享 AI 应用摘要与诚实活跃流向数 `{count} 条同步流向生效中`、`[⋯]` 菜单收纳暂停/恢复、中转开关、原地展开诊断与移除、入站通道感知「在线 · 入站通道」提示，以及直达按设备筛选「同步」页的「管理同步流向」快捷按钮；已移除旧版每设备「同步规则」弹窗，顶部保留点击节点或连线可直接跳转至按设备筛选「同步」页的「拓扑视图」）；桌面端所有目录输入均集成原生「选择文件夹」弹窗（`tauri-plugin-dialog`）。


### 5. 三层复合发现与非对称 NAT 双向在线感知
- `/api/v1/peers/discover` 并行运行三层无配置发现（总耗时约 1.2–1.6 秒）：
  1. **UDP 局域网定向广播信标（`UDP 18791`）**：基于网卡真实掩码单包覆盖 `/24`~`/16` 二层大子网；
  2. **mDNS 局域网广播与发现（`_agentloom._tcp.local.`）**：显式广播物理局域网地址，持续监听完整超时窗口，自动过滤本机与 FakeIP；
  3. **有界并发主动局域网探测（`discover_active_subnet_peers`）**：同时探测本机物理私有 `/24` 网段与可达的常见上级光猫/主路由 `/24` 网段（带 TUN 劫持保护上限），彻底解决路由器屏蔽组播或双层路由跨子网问题。
- **非对称 NAT 双向在线感知**：所有对等请求自动携带 `X-AgentLoom-Device-Id` / `Device-Name` / `Platform` / `Version` / `Listen-Url` 请求头，被连端自动记录入站活跃节点并在「设备列表」与「拓扑图」中同步展示在线状态，避免出现“只有一端显示已连接、另一端空白”的困惑。


### 6. 全场景网络环境适配矩阵
- **单子网家庭/办公网（`/24`、`/23`、`/22`、`/16`）**：三层并行发现——**UDP 局域网广播信标（`UDP 18791`，基于真实网卡掩码定向广播，单包覆盖任意掩码且不扫大网）** + **mDNS（`UDP 5353`）** + **物理局域网 `/24` 并发探测**。
- **双层路由 / 光猫 + 二级路由器**：自动检测可达的常见上级网关并有界探测上级 `/24`，内置单网段开放主机上限保护（防 Clash/Mihomo TUN 代理虚假放行）；非对称 NAT 下通过身份请求头实现两侧同步显示在线。
- **动态 IP（DHCP 租期变更 / 路由重启 / 切换有线与 Wi-Fi）**：按持久 `deviceId` 自动漫游自愈，离线节点定期重新发现并自动更新 `peers.json` 中的新地址。
- **虚拟网卡与 Mesh VPN（Docker / WSL2 / Hyper-V / Tailscale / ZeroTier / WireGuard）**：`lan_ip` 按接口名自动排除容器与虚拟机网桥，避免误广播与无效扫描；同时保留 Tailscale（`100.64.0.0/10`）等覆盖网地址作为次选可复制地址，支持跨城远程直连。
- **公共 / 酒店 / 校园网 AP 客户端隔离**：`diagnose_peer` 支持域名（`.local`/MagicDNS）与 IP 解析、FakeIP 识别与 TCP 探测，并给出明确可操作提示（切换个人热点或使用 Tailscale/ZeroTier 覆盖网地址）。
