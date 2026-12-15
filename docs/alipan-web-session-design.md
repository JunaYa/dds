# 阿里云盘网页会话接入设计（`alipan_web`）

> **文档状态**：已实现（个人构建，Cargo feature `alipan-web`，默认关闭）。现有云同步总览见 [docs/cloud-sync.md](cloud-sync.md)，协议抓包记录见 [docs/alipan-web-protocol.md](alipan-web-protocol.md)。
>
> **验证边界**：已完成桌面/插件 Rust 单测、前端单测/类型检查/生产构建、Android Debug APK/AAB 编译以及 iOS 真机登录与阿里云盘同步验证；桌面与 Android 端的多设备真机互同步与吊销/冲突验收待补充。
>
> **修订说明（2026-12-15）**：对照现有插件代码与 Tauri 2 能力评审后修订：
> - 控制面改为 Rust 原生实现，QuickJS 降级为远期可选项；
> - 大文件分片上传器推迟到 blob 存储设计之后；
> - 改为复用现有 `begin_auth` / `poll_auth` 契约；
> - 补充桌面凭据回传方案、Android 隔离前提、OSS 域名与 Referer、刷新令牌竞态，以及编译期开关。
>
> **修订说明（2026-12-15，抓包后）**：按 [alipan-web-protocol.md](alipan-web-protocol.md) 的实测结果修订：
> - 不再提取和保存 Cookie；
> - 设备签名改为按需启用；
> - `x-device-id` 由 App 自行生成；
> - 秒传改为一步；
> - 上传 `PUT` 禁止 `Content-Type`；
> - 同步目录固定在 `default_drive_id` 的根目录；
> - 白名单主机与错误码固化。

## 1. 背景与目标

### 1.1 动机

Little days 已内置 `tauri-plugin-cloud-sync` 与策略化的 `CloudProvider<R>` 架构，支持 iCloud 与阿里云盘官方公开客户端（OAuth PKCE 扫码）。官方通道依赖在开放平台注册应用并取得 `LITTLE_DAYS_ALIPAN_CLIENT_ID`，个人自用构建往往无法取得。

本方案新增一条**独立、可选、默认关闭的个人自用通道**，Provider ID 为 `alipan_web`：

1. 用户在 App 打开的隔离 WebView 中手动登录网页版阿里云盘，不需要开放平台应用；
2. 由 Rust 原生实现网页端控制面接口（会话校验与刷新、目录、上传、下载），复用现有安全传输边界；
3. 完整复用 `sync/engine.ts` 合并引擎、`SyncProvider.tsx` 调度器与 `transport.ts` 传输契约，不影响 iCloud 与官方 `alipan` 通道。

### 1.2 非目标与边界

- **不替代、不污染官方 `alipan`**：使用独立 Provider ID、独立安全存储槽位、独立凭据结构，绝不复用 `alipan` 槽位。
- **不做验证码或风控绕过**：登录与安全校验均由用户在可见的 WebView 中手动完成。
- **不进入发行包**：由编译期 Cargo feature `alipan-web` 控制，默认关闭。未启用时 `status` 返回 `configured:false`。App Store 与公开商店构建均不启用；仅用于个人桌面构建、Android 侧载和开发构建。
- **不跨云桥接**：不同 Provider、不同账号的数据严格隔离。
- **本期不做大文件、媒体分片上传**：当前照片内联在工作区数据中，尚无 blob 存储，也就没有调用方。见 §7。

---

## 2. 总体架构

```text
┌──────────────────────────────────────────────────────────────────────┐
│ React 前端 (apps/app/src/features/little-days/sync/)                  │
│ engine.ts / SyncProvider.tsx / transport.ts —— 不变                   │
│ providers.ts (+ alipan_web, authorization: "webview")                │
│ CloudSettings.tsx (+ webview 分支：不渲染二维码，显示"等待网页登录")     │
└──────────────────────────────┬───────────────────────────────────────┘
                               │ 现有命令：status / begin_auth / poll_auth
                               │          disconnect / pull / push
                               ▼
┌──────────────────────────────────────────────────────────────────────┐
│ tauri-plugin-cloud-sync (feature = "alipan-web")                     │
│                                                                      │
│  ┌──────────────────────┐   白名单凭据   ┌────────────────────────┐  │
│  │ 隔离登录 WebView      │──────────────►│ SecretStore (多槽位)    │  │
│  │ 桌面: 独立窗口        │  校验后写入    │ slot = "alipan_web"    │  │
│  │ iOS: WKWebView 非持久 │  并销毁窗口    └───────────┬────────────┘  │
│  │ Android: 独立 Profile │                           │ 仅 Rust 读取   │
│  └──────────────────────┘                           ▼                │
│  ┌────────────────────────────────────────────────────────────────┐  │
│  │ providers/alipan_web.rs  —— impl CloudProvider<R>              │  │
│  │ alipan_web/session.rs    —— 会话锁、令牌刷新                     │  │
│  │ alipan_web/api.rs        —— 控制面接口 (JSON, 域名白名单)        │  │
│  │ 复用 alipan.rs 中的 bounded()/signed_url()/snapshot_name()      │  │
│  └──────────────┬───────────────────────────────┬─────────────────┘  │
└─────────────────┼───────────────────────────────┼────────────────────┘
                  │ HTTPS + Bearer + x-device-id   │ HTTPS，下载仅带固定 Referer
                  ▼                               ▼
         阿里云盘网页 API                    OSS 预签名地址 (上传/下载)
```

**原则**：控制面（带凭据的 JSON 接口）和数据面（预签名对象存储读写）使用不同的请求构造路径。发往对象存储的请求**绝不附带 `Authorization`、Cookie、`x-device-id` 或签名头**；下载只允许 §5.3 中的固定 `Referer`，上传不带任何额外请求头（包括 `Content-Type`）。

---

## 3. 登录与会话提取

### 3.1 前端：复用现有授权契约

`transport.ts` **不新增命令**，沿用现有 `begin_auth` / `poll_auth` 语义：

| 命令 | `alipan_web` 行为 |
| --- | --- |
| `begin_auth` | 打开隔离登录 WebView，返回 `{ url, expiresAt }`（`url` 为登录页地址，仅用于展示；`expiresAt` 为本次登录会话时限，默认 10 分钟） |
| `poll_auth` | 凭据已提取、校验并写入安全存储后返回 `true`；进行中返回 `false`；用户关闭窗口、超时或校验失败时返回错误，并清空待定状态 |
| `disconnect` | 关闭可能存在的登录窗口，删除 `alipan_web` 槽位 |

前端改动：

- `providers.ts`：`authorization` 扩展为 `"system" | "qr" | "webview"`，注册 `alipan_web`（文案、平台、风险说明、连接/重连/断开标签、`webviewInstruction`）。
- `CloudSettings.tsx`：`authorization === "webview"` 时，按钮触发 `beginAuthorization`，复用现有轮询逻辑，但显示"请在弹出的窗口中完成登录"，不渲染 `<img>`。仅使用 `@vita/ui` 共享组件。
- `i18n/messages*.ts`：补齐简、繁、英文案与风险提示。
- Token 不会回传前端。

### 3.2 平台登录实现

#### 桌面（macOS / Windows / Linux）

1. 用 `WebviewWindowBuilder` 创建标签为 `alipan-web-login` 的窗口，开启 `incognito(true)`，并使用独立 `data_directory`。不把该标签加入任何 capability，因此窗口内页面无法调用任何插件命令。
2. `on_navigation` 执行导航白名单（§3.3）。
3. **凭据回传：导航截获。** Tauri `eval()` 没有返回值，登录窗口又不开放 IPC，因此采用下面的方式，只用 Tauri 公共 API、三个桌面平台通用：
   - 通过 `initialization_script` 注入一个只读轮询脚本。它仅在 `location.origin` 为主站域、且 `localStorage.token` 可以解析为包含必需字段的对象时，按**显式白名单键**组装 JSON。白名单为 `access_token`、`refresh_token`、`user_id`、`default_drive_id`，四项均必需；不读取 `document.cookie`；
   - 再执行 `location.replace("https://alipan-web-callback.invalid/#" + encodeURIComponent(json))`；
   - Rust 在 `on_navigation` 中识别 `alipan-web-callback.invalid` 主机，取出 fragment 后返回 `false` 取消导航。该保留域名永不解析，数据不离开进程。
4. **不读取 Cookie**：实测控制面只需 Bearer（协议 §1.4、§2）。
5. 拿到数据后，Rust 按以下顺序处理，成功后写入安全存储，再关闭窗口：
   1. 生成本机 `device_id`；
   2. 立即调用 `refresh_session` 轮换令牌并取得 `expires_in`；
   3. 调用 `verify_session` 校验账号与 `drive_id`。
6. 窗口关闭或超时：丢弃待定会话，**不覆盖**已保存凭据。

备选方案：用 `with_webview` 调各平台原生的带回调 evaluate 接口（WKWebView `evaluateJavaScript:completionHandler:`、WebView2 `ExecuteScript`、webkit2gtk `evaluate_javascript`）。需要三套平台代码，仅在导航截获方案验证不可行时采用。

#### iOS（仅开发构建）

在 `CloudSyncPlugin.swift` 中新增 `openWebLogin` / `closeWebLogin`：

- 模态展示 `WKWebView`，配置 `WKWebsiteDataStore.nonPersistent()`；
- 用 `WKNavigationDelegate` 执行白名单；
- 用 `evaluateJavaScript` 的回调读取白名单字段，不读取 Cookie；
- 结果经插件回传 Rust，不经过主 WebView。

#### Android（侧载与开发构建）

`CookieManager` 与 WebView 存储**进程内全局共享**，普通 `WebView` 无法与主应用隔离，"会话结束清理 Cookie"会误删主 WebView 的状态。因此：

- **前提**：用 androidx.webkit 的 Multi-Profile（`WebViewFeature.MULTI_PROFILE`，需要 WebView 110 及以上）为登录页创建独立 Profile（如 `little-days-alipan-web`），结束后删除该 Profile；
- **不满足前提时**：`status` 返回 `configured:false`，并给出"系统 WebView 版本过低"的提示，**不降级为共享存储**；
- 登录界面使用独立 `Activity`，通过 `evaluateJavascript` 回调提取白名单字段，不读取 Cookie；
- `build.gradle.kts` 增加 `androidx.webkit` 依赖。

### 3.3 导航白名单

- 仅允许 `https`、默认端口、URL 中不含用户信息；
- 顶层与子框架导航只放行阿里云盘主域和官方登录授权域。已固化为 `www.alipan.com`、`auth.alipan.com`、`passport.alipan.com`（协议 §1.1，扫码登录路径）；密码、短信、风控路径如出现新主机，真机验收时补充；
- 拒绝其他主机、IP 字面量、`localhost`、自定义 scheme（`alipan-web-callback.invalid` 由宿主截获，不放行）；
- `on_navigation` 不约束子资源（脚本、样式、图片）加载，这是可以接受的：子资源不能绕过凭据提取的白名单。

### 3.4 多槽位安全存储

| 平台 | 现有 `alipan` | 新增 `alipan_web` | 改造点 |
| --- | --- | --- | --- |
| Desktop (`keyring`) | `("Little days cloud sync", "alipan")` | `("Little days cloud sync", "alipan_web")` | `Cloud::secret(slot)` / `save_secret(slot, value)`，`slot` 必须属于 `enum SecretSlot { Alipan, AlipanWeb }` |
| iOS | `kSecAttrAccount = "alipan"` | `kSecAttrAccount = "alipan_web"` | `SecretArgs` 增加 `slot`，缺省为 `"alipan"` 以兼容旧调用；超出白名单的值一律拒绝 |
| Android | `noBackupFilesDir/alipan-credential` | `noBackupFilesDir/alipan_web-credential` | 同上；沿用 Keystore `AES/GCM/NoPadding` 与原子替换 |

官方通道的 `Credential` 结构保持不变。网页通道使用独立结构，仅存在于 Rust 与系统安全存储中：

```rust
#[derive(Clone, Serialize, Deserialize)]
struct WebCredential {
    access_token: String,
    refresh_token: String,
    expires_at: u64,
    account: String,          // user_id，稳定账号标识
    drive_id: String,         // user/get 的 default_drive_id
    device_id: String,        // App 生成的 24 位小写 hex，作为 x-device-id；重新登录时保留原值
    signing_key: Option<String>, // 预留：设备签名私钥（hex），仅在服务端强制签名后启用（§4.5）
    sync_folder_id: Option<String>,
}
```

---

## 4. 控制面（Rust 原生）

### 4.1 为什么不用 QuickJS

原方案用 QuickJS 承载易变的网页协议，理由是"接口变化时只改脚本"。评审结论是暂不引入：

- 驱动脚本打包在插件内，修改脚本仍需重新编译发版，热更新的收益不成立；若改为远程下发，则引入动态代码执行风险，与本项目安全边界冲突；
- 成本明显：rquickjs 的 iOS/Android 交叉编译（bindgen）、异步宿主函数与计时器、内存和中断管理、约 1 MB 体积；
- 控制面只有约 8 个 JSON 接口，参照现有 `alipan.rs` 用 Rust 实现约两三百行，可直接单测。

若日后接口变动频繁且确有需要，再按附录 A 引入。

### 4.2 模块与接口

`alipan_web/api.rs` 实现以下方法，全部只处理 JSON 元数据：

| 方法 | 说明 |
| --- | --- |
| `verify_session` | `POST user.aliyundrive.com/v2/user/get`，返回 `account`（`user_id`）与 `drive_id`（`default_drive_id`）；登录完成时调用 |
| `refresh_session` | `POST api.aliyundrive.com/token/refresh`，请求体 `{refresh_token}`，无需 Authorization（见 §4.4） |
| `ensure_folder` | `adrive/v2/file/createWithFolders`，在 `root` 下创建 `Little-days-sync-v1`（`type: "folder"`，`check_name_mode: "refuse"`）。新建返回 200；已存在返回 201 + `exist: true` 与已有 `file_id`，两者都视为成功 |
| `list_files` | `adrive/v3/file/list`，分页列举，5,000 条上限，重复 marker 视为环并报错（与 `alipan.rs::files` 一致） |
| `create_upload` | `adrive/v2/file/createWithFolders`，一步秒传，见 §5.2 |
| `complete_upload` | `adrive/v2/file/complete` |
| `get_download_url` | `v2/file/get_download_url`，返回 `url` 与 `expiration` |

控制面请求约束：

- 只允许访问白名单主机：`api.aliyundrive.com`、`user.aliyundrive.com`，以及等价的 `api.alipan.com`、`user.alipan.com`（协议 §2）；
- 强制 HTTPS、禁用重定向（共用现有 `Policy::none()` 客户端）；
- 响应体上限 2 MiB（复用 `bounded()`）；
- Rust 注入 `Authorization: Bearer`、`x-device-id`、`Content-Type: application/json`；不发送 Cookie；本期不发送 `x-signature`（§4.5）。

### 4.3 账号锁定

`pull` / `push` 前校验 `WebCredential.account` 与工作区绑定账号一致，不一致立即报错 `"Cloud account changed. Reconnect to continue"`，与现有契约一致。

### 4.4 令牌刷新与会话锁

网页端刷新会**返回新的 refresh_token**。实测旧值当下没有立即作废（协议 §4），但这是服务端可以随时收紧的宽限行为。为避免并发刷新造成凭据分叉，仍然要求：

- `Cloud` 增加独立的 `web_session: Mutex<()>`。所有读取凭据并可能刷新的路径，都在这把锁内完成"读取 → 判断 → 刷新 → 落盘"；
- 刷新判定：`expires_at <= now + 300` 时先刷新；请求返回 401 时，在锁内重读凭据，若已被别的调用刷新则直接重试，否则刷新一次；
- **先持久化后使用**：新 token 成功写入安全存储后才用于后续请求；写入失败则视为会话不可用；
- 判定为会话失效的情况：刷新返回 400 `InvalidParameter.RefreshToken`（清除槽位）、强制刷新后仍返回 401 `AccessTokenInvalid`、401 `UserDeviceOffline`、风控或验证要求。此时返回 `"Alipan web session expired. Open web login to continue"`，由调度器按现有逻辑暂停，**不自动重试**；
- 网络错误、TLS 中断（采集时偶发）、5xx 视为瞬时错误，不清除凭据；
- 现有 `credentials()` 对过期直接报错，只服务官方通道；`alipan_web` 使用独立的 `web_credentials()`。

### 4.5 设备签名（按需启用）

采集时服务端**不强制** `x-signature`：只带 Bearer 时，所有用到的接口都成功（协议 §5）。网页端会建立 secp256k1 设备会话并在每个请求上签名，完整算法见协议 §3。

- **本期不实现签名**，`k256` 依赖不引入；`WebCredential.signing_key` 字段保留，便于以后不迁移数据即可启用；
- 若服务端开始强制签名（表现为未签名请求出现新的 401/403 错误码，或 `UserDeviceOffline`），按协议 §3 实现 `create_session` / `renew_session` 与 `x-signature`，作为独立的后续任务。

---

## 5. 数据面：快照同步

### 5.1 Pull

复用 `alipan.rs` 的规则与上限：

- `Little-days-sync-v1` 目录，`{sha256}-{uuid}.json` 命名，使用 `snapshot_name()` 校验；
- 仅处理 `status == "available"` 的文件；
- 单文件 20 MiB、总量 100 MiB、最多 1,000 个唯一快照、列举上限 5,000；
- 下载后校验 SHA-256 与文件名前缀一致；
- 超限时明确报错，不截断，不把失败当成"空结果成功"。

### 5.2 Push

1. `push` 命令（不变）已校验大小、Schema v1，并计算哈希名；
2. 幂等去重：列举到同哈希且内容一致的快照时直接返回；
3. 一步秒传：`create_upload` 直接携带 `content_hash`（全量 SHA-1，大写 hex）、`content_hash_name: "sha1"`、`proof_code`、`proof_version: "v1"`、`size`、单分片。**不使用 `pre_hash`**：实测 1 KiB 重复内容不会触发 `PreHashMatched`，而快照 ≤ 20 MiB，全量 SHA-1 开销可以忽略。`proof_code` 的算法见协议 §6。响应与处理：
   - `rapid_upload: true` → 结束；
   - 普通上传响应（带 `part_info_list`）→ 进入第 4 步；
   - 201 + `exist: true`（文件名冲突，快照名含 UUID，正常不会出现）→ 报错；
   - 若 `proof_code` 被拒（400），去掉 `content_hash` 相关字段后重试一次普通上传；
4. 无凭据 `PUT` 上传到 `part_info_list[0].upload_url`（§5.3），**不带 `Content-Type`**（否则 403 `SignatureDoesNotMatch`），再调用 `complete_upload`；
5. 失败可重试；未完成的上传不会出现在 `available` 列表中，也不会被合并。

快照不超过 20 MiB，单分片即可满足，**本期不实现多分片**。

### 5.3 对象存储地址校验

实测（协议 §7）：上传和下载地址都在 `cn-beijing-data.aliyundrive.net`。下载**必须**带 `Referer: https://www.alipan.com/`，否则返回 400 `AuthorizationArgumentError`；上传不需要 Referer。

- 将 `signed_url()` 泛化为 `signed_url(value, allowed_suffixes)`：
  - 官方通道继续使用现有后缀；
  - 网页通道使用 `.aliyundrive.net`，并保留 `.aliyuncs.com` 作为候选，真机验收时确认是否需要；
- 保持现有约束：仅 HTTPS、无端口、无用户信息、禁用重定向；增加 IP 字面量拒绝；
- 下载请求只允许附加固定的 `Referer` 和 `Range`；上传请求不附加任何头。两者都**不附加** `Authorization`、Cookie、`x-device-id`、`x-signature`；
- 下载保持 `Range: bytes=0-20MiB` 与 `bounded()` 限长。

---

## 6. 代码改动清单

| 层级 | 文件 | 类型 | 说明 |
| --- | --- | --- | --- |
| 文档 | `docs/alipan-web-session-design.md` | 新增 | 本文 |
| 文档 | `docs/cloud-sync.md` | 更新 | 新增 `alipan_web` 个人构建启用命令、风险与限制说明 |
| 文档 | `docs/alipan-web-protocol.md` | 新增 | 抓包记录，`protocol.rs` 常量的依据 |
| 前端 | `sync/providers.ts` | 修改 | `authorization: "webview"`，注册 `alipan_web` |
| 前端 | `sync/CloudSettings.tsx` | 修改 | `webview` 分支 UI，复用 begin/poll 轮询 |
| 前端 | `sync/transport.ts` | 不变 | 现有 `{url, expiresAt}` 与 `boolean` 契约已满足 |
| 前端 | `i18n/messages*.ts` | 修改 | 简、繁、英文案与风险提示 |
| 前端测试 | `providers.test.ts` / `CloudSettings.test.tsx` | 修改 | webview 分支渲染与轮询 |
| Rust | `plugins/cloud-sync/Cargo.toml` | 修改 | feature `alipan-web`；可选依赖 `sha1`、`md-5`、`k256` |
| Rust | `src/lib.rs` | 修改 | `SecretSlot`；`secret(slot)` / `save_secret(slot, …)`；`web_session` 锁；登录待定状态 |
| Rust | `src/alipan.rs` | 修改 | `signed_url` 接受允许后缀列表；导出共用的辅助函数 |
| Rust | `src/providers/mod.rs` | 修改 | 始终注册 `"alipan_web"`；feature 关闭时为 stub（见 §8.5） |
| Rust | `src/providers/alipan_web.rs` | 新增 | `impl CloudProvider<R>` |
| Rust | `src/alipan_web/{mod,protocol,api,session,hashing,login}.rs` | 新增 | 凭据与回调校验、协议常量、控制面、会话刷新、秒传哈希、桌面/移动登录桥接 |
| 权限 | `permissions/default.toml` | 不变 | 未新增命令 |
| iOS | `ios/Sources/CloudSyncPlugin.swift` | 修改 | `slot` 参数；`openWebLogin` / `pollWebLogin` / `closeWebLogin` |
| Android | `android/.../{CloudSyncPlugin,WebLoginActivity}.kt`、`build.gradle.kts`、`AndroidManifest.xml` | 修改/新增 | `slot` 参数；Multi-Profile 登录 Activity；`androidx.webkit` |
| 应用 | `src-tauri/Cargo.toml` | 修改 | 个人构建通过 feature 透传启用 |

---

## 7. 推迟项：大文件与媒体分片上传

原方案中的"场景 B"（`upload_enqueue` / `pause` / `resume` / `cancel` / `list`、进度事件、断点续传状态机）**推迟**，前置条件：

1. 先完成照片和媒体的 blob 存储设计（见 `cloud-sync.md` "Current limits"），明确调用方与引用模型；
2. 届时上传入口**不得接受前端传入的任意 `localPath`**：只接受对话框选中的文件句柄，或应用私有目录中由 Rust 生成的路径，避免形成任意文件读取原语；
3. 上传任务与同步共用 §4.4 的 `web_session` 锁进行刷新，不得各自刷新；
4. 原方案中的以下约束届时仍然适用：
   - 持久化任务不保存 `upload_url`、令牌和 Cookie；
   - 分片 10 MiB 起、不超过 10,000 片；
   - 64 KiB 流式哈希；
   - 预签名 URL 过期（403）时，先核对文件大小与 mtime，再续期剩余分片；
   - 全局 2 任务、每任务 2–3 分片并发；
   - 429 和 5xx 指数退避，最多 4 次，间隔上限 60s。

---

## 8. 安全与合规检查表

1. **零凭据泄漏**：
   - Token、签名私钥（若启用）、预签名 URL 不写入 localStorage、备份、日志、错误文案或诊断信息；
   - 错误只映射为固定文案，不透传原始响应头或带签名的 URL；
   - 导航截获使用的 fragment 不写日志。
2. **登录窗口零权限**：`alipan-web-login` 不出现在任何 capability 中；测试断言 capability 文件只授权 `main`。
3. **账号切换保护**：见 §4.3。
4. **刷新与风控退让**：见 §4.4，不静默循环重试。
5. **发行边界**：feature 默认关闭；未启用时注册表保留 `alipan_web` 的 stub，`status` 返回 `configured:false`，其他操作报错。这样前端可以直接沿用已有的 `setupMessage` 流程。
6. **合规风险**：网页端私有接口属于非公开契约，存在服务条款限制与随时变更的风险，仅面向个人自用构建，并在 UI 风险说明中明示。

---

## 9. 分阶段实施与验证

### Phase 0：协议确认（已完成，2026-12-15）

结果见 [alipan-web-protocol.md](alipan-web-protocol.md)，已写回 §3.2–§5.3。未覆盖项见该文档 §9，在真机验收时补充。

### Phase 1：多槽位存储与桌面登录

- 三平台完成 `SecretStore` 多槽位改造，`alipan` 原有测试全部回归通过；
- 实现桌面隔离登录窗口、导航白名单、导航截获回传；
- 接通 `status`、`begin_auth`、`poll_auth`、`disconnect` 与 `CloudSettings.tsx` 闭环。

### Phase 2：控制面与快照同步

- 实现 `api.rs`、`session.rs`（会话锁、先落盘后使用、401 处理）、`signed_url` 泛化；
- 实现 `pull` / `push`，跑通与 `engine.ts` 的三向合并、冲突保留与失败重试。

### Phase 3：移动端登录

- iOS 开发包：非持久 `WKWebView`；
- Android：Multi-Profile 登录，低版本 WebView 明确不可用。

### 验证

- 前端：`pnpm check:ui`、`pnpm typecheck`、`pnpm test`、`pnpm build`。
- Rust：`cargo test --manifest-path apps/app/src-tauri/Cargo.toml --features alipan-web`，以及不带 feature 的一次运行，覆盖：
  - 多槽位隔离与非法槽位拒绝；
  - 导航白名单与回调截获解析（畸形或超长 fragment 拒绝）；
  - 控制面与对象存储主机拒绝（含 IP 字面量、端口、用户信息、伪造后缀）；
  - 对象存储请求不携带 `Authorization`、Cookie、`x-device-id`；上传不带 `Content-Type`，下载带固定 Referer；
  - 并发刷新只发生一次，且新 token 先落盘；
  - 账号不一致时拒绝；
  - 校验和不匹配时拒绝；
  - 分页环与上限处理；
  - feature 关闭时 `alipan_web` 的 status 为 `configured:false`，其他操作报错。
- 真机实测（合成数据，**不使用真实宝宝记录**）：
  - 两台设备登录同一测试账号 → 离线编辑 → 同步收敛 → 冲突解决；
  - 令牌到期自动刷新；
  - 刷新令牌失效后提示重新登录；
  - 切换账号被拒绝；
  - 断开后本地凭据被清除，主应用 WebView 状态不受影响（Android 重点验证）。

---

## 附录 A：QuickJS 控制面（远期可选）

满足以下**全部**条件时再评估引入：

- 网页端接口在 Phase 2 之后频繁变化；
- 存在可信、签名校验的脚本分发渠道，或明确只用于本地开发覆盖；
- rquickjs 在全部目标平台的交叉编译已验证。

届时沿用原设计约束：

- 堆 64 MiB、栈 1 MiB；
- 30s 超时，用中断处理器强制中断；
- 异常后销毁实例；
- 宿主只暴露 `http`（白名单域、无重定向、由 Rust 注入凭据）、`crypto`（原生原语）、`session`（仅刷新回写）；
- 严禁文件正文进入 JS 堆。

脚本契约与 §4.2 的 Rust 方法一一对应，Rust 侧继续负责 Schema 校验、会话锁和数据面。
