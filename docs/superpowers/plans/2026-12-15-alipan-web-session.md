# Alipan Web Session Provider (`alipan_web`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 新增一个可选、默认关闭的云同步 provider `alipan_web`。用户在隔离 WebView 中登录网页版阿里云盘后，用现有同步引擎完成快照的 pull 和 push。

**Architecture:**
- 在 `tauri-plugin-cloud-sync` 中，用编译期 feature `alipan-web` 打开一个 Rust 原生 adapter。
- 登录走现有 `begin_auth` / `poll_auth` 契约。桌面端用"导航截获"回传白名单凭据；iOS 和 Android 由原生插件提供 `openWebLogin` / `pollWebLogin` / `closeWebLogin`。
- 控制面（Bearer + `x-device-id` 的 JSON 请求）和数据面（预签名 OSS URL：下载只带固定 Referer，上传不带任何头）分开构造请求。
- 协议细节以 `docs/alipan-web-protocol.md`（Task 0 产出，已完成）为准。
- 令牌刷新在一把独立的会话锁内完成，新令牌先落盘再使用。

**Tech Stack:**
- Rust：Tauri 2.13、reqwest 0.12 (rustls)、tokio、sha2/sha1/md-5、keyring（本期不引入 k256，设备签名按需启用）
- Swift：WKWebView；Kotlin：androidx.webkit Multi-Profile
- 前端：React + vitest + zod

**Spec:** `docs/alipan-web-session-design.md`（下文用"设计 §N"引用）；`docs/alipan-web-protocol.md`（下文用"协议 §N"引用）

## Global Constraints

**Provider 与构建**
- Provider ID：`alipan_web`。安全存储槽位：`"alipan_web"`（桌面 keyring service `"Little days cloud sync"`；iOS `kSecAttrAccount = "alipan_web"`；Android 文件 `noBackupFilesDir/alipan_web-credential`）。不得读写 `alipan` 槽位。
- Cargo feature：插件 `alipan-web`，应用 `alipan-web = ["tauri-plugin-cloud-sync/alipan-web"]`，默认关闭。
- 本地启用方式：`pnpm tauri dev --features alipan-web` / `pnpm tauri build --features alipan-web`。
- feature 关闭时，`alipan_web` 仍在注册表中，但 `status` 返回 `{"configured":false,"connected":false}`，其他操作返回 `"Alipan web session is not enabled in this build"`（设计 §8.5）。

**沿用现有同步规则**
- 同步目录：`Little-days-sync-v1`。
- 快照命名：`{sha256}-{uuid}.json`，用现有 `snapshot_name()` 校验。
- 上限：单文件 20 MiB（`MAX_BYTES`）、单次 pull 总量 100 MiB、最多 1,000 个唯一快照、列举上限 5,000 条；分页 marker 重复时报错 `"Invalid cloud pagination"`。
- 控制面响应体上限 2 MiB（`bounded()`）。HTTP 客户端沿用现有 `redirect::Policy::none()` 与 30s 超时。

**对象存储请求**
- 只允许 HTTPS，不允许端口、用户信息、IP 字面量。
- 网页通道允许的后缀：`.aliyundrive.net`、`.aliyuncs.com`（协议 §7）。
- 下载只允许附加 `Referer: https://www.alipan.com/` 与 `Range`；上传 `PUT` 不附加任何头，**包括 `Content-Type`**（否则 403 `SignatureDoesNotMatch`）。两者都绝不附加 `Authorization`、Cookie、`x-signature`、`x-device-id`。

**控制面请求**
- 主机白名单（精确匹配）：`api.aliyundrive.com`、`user.aliyundrive.com`、`api.alipan.com`、`user.alipan.com`。
- 请求头只有 `Authorization: Bearer <access_token>`、`x-device-id: <WebCredential.device_id>`、`Content-Type: application/json`。不发 Cookie，不发 `x-signature`（设计 §4.5）。
- `device_id`：登录时由 App 生成 24 位小写 hex；重新登录同一槽位时沿用旧值。
- 同步目录位于 `default_drive_id` 的 `root` 下。

**令牌与登录时限**
- 刷新阈值：`expires_at <= now + 300`。遇到 401 时最多强制刷新一次。
- 登录会话时限 600 秒（`begin_auth` 返回的 `expiresAt = now + 600`）。
- 回调主机：`alipan-web-callback.invalid`；fragment 上限 16 KiB。

**错误文案（用户可见，原样使用）**

| 场景 | 文案 |
| --- | --- |
| 令牌失效 | `"Alipan web session expired. Open web login to continue"` |
| 登录被取消 | `"Web login was cancelled"` |
| 登录超时 | `"Web login expired"` |
| Android WebView 过旧 | `"Alipan web login needs a newer Android System WebView"` |
| 账号不一致 | `"Cloud account changed. Reconnect to continue"` |

**安全**
- Token、预签名 URL 不得出现在错误文案、日志、`Debug` 输出或前端响应中。`WebCredential` 不派生 `Debug`。

**前端**
- 只使用 `@vita/ui` 共享组件。新增文案要同时加到 `messages.ts`（简体）与 `messages.zh-TW.ts`（繁体）；英文即 key。

## Review Focus

1. **用户中途关闭登录窗口或登录超时**：`poll_auth` 返回 "cancelled"/"expired" 错误，已保存的凭据保持不变，前端回到可以重新连接的状态。→ Task 8、Task 9
2. **refresh_token 被服务端判定无效**（例如在网页端退出、长期未用）：删除 `alipan_web` 槽位，`status` 变为未连接，返回"会话失效"文案，不循环重试；而网络错误或 5xx 不得删除凭据。→ Task 4
3. **回调 fragment 被篡改**（超长、非 JSON、缺字段、含额外键、值含控制字符）：一律拒绝，且不写存储。→ Task 8
4. **用户在网页里登录了与工作区绑定不同的账号**：保存成功，但下一次 pull/push 返回账号不一致错误，不覆盖数据。→ Task 7
5. **秒传 `proof_code` 被服务端拒绝（400），或带 `content_hash` 但云端没有该内容**（协议 §5.3 未验证项）：前者回退普通上传一次，后者按普通上传处理；两种情况都不得误判为成功。→ Task 7

---

## File Structure

```text
apps/app/src-tauri/plugins/cloud-sync/
  Cargo.toml                       feature alipan-web + 可选依赖；dev-dep tokio macros/rt
  build.rs                         命令列表不变
  src/lib.rs                       SecretSlot；secret(slot)/save_secret(slot,..)；Cloud 新字段
  src/alipan.rs                    signed_url(value, suffixes)；ALIPAN_OSS_SUFFIXES；共用 helper 改 pub(crate)
  src/providers/mod.rs             注册 "alipan_web"
  src/providers/alipan_web.rs      CloudProvider 实现（feature 关闭时为 stub）
  src/alipan_web/mod.rs            WebCredential、LoginPayload、WebLoginState
  src/alipan_web/protocol.rs       主机、端点、白名单键、Referer 等常量（取值见协议文档）
  src/alipan_web/session.rs        会话锁内的刷新编排（纯逻辑，可注入）
  src/alipan_web/api.rs            控制面请求构造与响应解析
  src/alipan_web/hashing.rs        content_hash / proof_code / new_device_id
  src/alipan_web/login.rs          导航策略、回调解析、桌面窗口、移动端桥接
  ios/Sources/CloudSyncPlugin.swift            slot 参数；open/poll/closeWebLogin
  android/.../CloudSyncPlugin.kt               slot 参数；open/poll/closeWebLogin
  android/.../WebLoginActivity.kt              Multi-Profile 登录 Activity（新增）
  android/build.gradle.kts                     androidx.webkit
  android/src/main/AndroidManifest.xml         注册 WebLoginActivity
apps/app/src-tauri/Cargo.toml                  [features] alipan-web
apps/app/src/features/little-days/sync/providers.ts(+test)
apps/app/src/features/little-days/sync/CloudSettings.tsx(+test)
apps/app/src/features/little-days/i18n/messages.ts, messages.zh-TW.ts
docs/alipan-web-protocol.md                    Task 0 抓包结论（已完成）
docs/alipan-web-session-design.md, docs/cloud-sync.md
```

插件测试命令（下文简称 `$T`）：

```bash
cargo test --manifest-path apps/app/src-tauri/plugins/cloud-sync/Cargo.toml --features alipan-web
```

不带 feature 的回归：`cargo test --manifest-path apps/app/src-tauri/plugins/cloud-sync/Cargo.toml`

---

### Task 0: 协议确认（已完成，2026-12-15）

**产出：** `docs/alipan-web-protocol.md`。设计文档已按其结论修订：去掉 Cookie、签名按需启用、一步秒传、上传禁止 `Content-Type`、使用 `default_drive_id`。

- [x] 用测试账号在隔离浏览器中完成登录、列举、建目录、上传、秒传、下载与刷新，并记录脱敏结果。
- [ ] **Commit**：

```bash
git add docs/alipan-web-protocol.md docs/alipan-web-session-design.md docs/cloud-sync.md docs/superpowers/plans/2026-12-15-alipan-web-session.md
git commit -m "docs: record Alipan web protocol findings and sync design"
```

协议文档 §9 列出的未覆盖项在 Task 12 的真机验收中补充。

---

### Task 1: 安全存储多槽位（Rust、iOS、Android）

**Files:**
- Modify: `apps/app/src-tauri/plugins/cloud-sync/src/lib.rs`（`secret` / `save_secret` / `credentials`）
- Modify: `apps/app/src-tauri/plugins/cloud-sync/src/alipan_auth.rs`（`poll_auth`、`disconnect` 的调用点）
- Modify: `apps/app/src-tauri/plugins/cloud-sync/ios/Sources/CloudSyncPlugin.swift:6,13-32`
- Modify: `apps/app/src-tauri/plugins/cloud-sync/android/src/main/java/com/dds/cloudsync/CloudSyncPlugin.kt:20,33-64`

**Interfaces:**
- Produces（`lib.rs`）：
  - `#[derive(Clone, Copy, PartialEq, Eq, Debug)] pub(crate) enum SecretSlot { Alipan, AlipanWeb }`，以及 `impl SecretSlot { pub(crate) fn as_str(self) -> &'static str }`，分别返回 `"alipan"` / `"alipan_web"`；
  - `Cloud::secret(&self, slot: SecretSlot) -> Result<Option<String>, String>`；
  - `Cloud::save_secret(&self, slot: SecretSlot, value: Option<String>) -> Result<(), String>`。
- 移动端参数：`readSecret` 为 `{"slot": "<slot>"}`，`writeSecret` 为 `{"slot": "<slot>", "value": <string|null>}`。缺少 `slot` 时按 `"alipan"` 处理；不在白名单内的值直接 reject。

- [ ] **Step 1: 写失败测试（`lib.rs` 末尾 `#[cfg(test)] mod slot_tests`）**

```rust
#[test] fn slot_names_are_fixed_and_distinct() {
    assert_eq!(SecretSlot::Alipan.as_str(), "alipan");
    assert_eq!(SecretSlot::AlipanWeb.as_str(), "alipan_web");
}
```

- [ ] **Step 2: 运行 `$T slot_names`**，预期编译失败：`SecretSlot` 未定义。
- [ ] **Step 3: 实现 `SecretSlot`，给 `secret` / `save_secret` 加 `slot` 参数。**
  - 桌面端用 `keyring::Entry::new("Little days cloud sync", slot.as_str())`；
  - 移动端在 JSON 中带上 `slot`；
  - 现有调用点（`credentials()`、`alipan_auth::poll_auth`、`alipan_auth::disconnect`）全部传 `SecretSlot::Alipan`。
- [ ] **Step 4: 修改 iOS。**
  - `SecretArgs` 改为 `{ let slot: String?; let value: String? }`；
  - 新增 `private func key(_ slot: String) throws -> [String: Any]`：`slot ?? "alipan"` 不属于 `["alipan","alipan_web"]` 时抛 `CloudFailure("Invalid secret slot")`；
  - `readSecret` 解析参数，改用 `key(slot)`；`writeSecret` 同样改用 `key(slot)`。
- [ ] **Step 5: 修改 Android。**
  - `SecretArgs` 增加 `var slot: String? = null`；
  - `file(slot)` 返回 `File(noBackupFilesDir, "$slot-credential")`，只接受 `"alipan"` / `"alipan_web"`，其他值 reject；
  - `readSecret` 也改为解析 `SecretArgs`；
  - Keystore 别名 `little-days-cloud-v1` 不变，两个槽位共用同一把密钥。
- [ ] **Step 6: 运行 `$T`，以及不带 feature 的回归命令**，预期全部 PASS（包括 `alipan.rs` 原有测试）。
- [ ] **Step 7: 编译移动端**：`pnpm --filter @little-days/app tauri android build --debug --target aarch64` 与 `pnpm build:ios:sim`，预期两端都编译通过。
- [ ] **Step 8: Commit**：`git commit -m "refactor(cloud-sync): store credentials in named secure slots"`

---

### Task 2: feature 开关、provider 注册与前端定义

**Files:**
- Modify: `apps/app/src-tauri/plugins/cloud-sync/Cargo.toml`
- Modify: `apps/app/src-tauri/Cargo.toml`
- Create: `apps/app/src-tauri/plugins/cloud-sync/src/providers/alipan_web.rs`
- Modify: `apps/app/src-tauri/plugins/cloud-sync/src/providers/mod.rs`
- Modify: `apps/app/src/features/little-days/sync/providers.ts`、`providers.test.ts`
- Modify: `apps/app/src/features/little-days/i18n/messages.ts`、`messages.zh-TW.ts`

**Interfaces:**
- Produces：`pub(super) struct AlipanWeb;`，在 `providers::get` 中映射 `"alipan_web"`；
- `ProviderDefinition.authorization: "system" | "qr" | "webview"`；新增可选字段 `webviewInstruction?: string`；
- `providers.alipan_web` 的 `platforms: ["ios", "other"]`。

- [ ] **Step 1: 写失败的 Rust 测试**
  - `providers/mod.rs` 的 `registry_rejects_unknown_providers` 增加 `assert!(get::<tauri::Wry>("alipan_web").is_ok());`；
  - `alipan_web.rs` 增加 `#[cfg(all(test, not(feature = "alipan-web")))]` 测试 `disabled_build_reports_unconfigured`：直接断言 stub 用于 status 的常量 JSON `DISABLED_STATUS` 等于 `{"configured":false,"connected":false}`。

- [ ] **Step 2: 写失败的前端测试（`providers.test.ts`）**

```ts
it("registers the opt-in web session provider with webview authorization", () => {
  expect(availableProviders(true)).toEqual(["icloud", "alipan", "alipan_web"]);
  expect(availableProviders(false)).toEqual(["alipan", "alipan_web"]);
  expect(providerDefinition("alipan_web").authorization).toBe("webview");
  expect(providerSchema.parse("alipan_web")).toBe("alipan_web");
});
```

  同时把已有的 `offers cross-platform Alipan alongside iCloud on iOS` 中两个 `toEqual` 改成新列表。

- [ ] **Step 3: 运行测试确认失败**：`$T registry` 与 `pnpm --filter @little-days/app exec vitest run src/features/little-days/sync/providers.test.ts`，预期 FAIL。

- [ ] **Step 4: 修改 Cargo**
  - 插件 `Cargo.toml`：

    ```toml
    [features]
    alipan-web = ["dep:sha1", "dep:md-5"]
    ```

    依赖 `sha1 = { version = "0.10", optional = true }`、`md-5 = { version = "0.10", optional = true }`；不引入 `k256`（设计 §4.5）；
  - `[dev-dependencies] tokio = { version = "1", features = ["sync", "macros", "rt"] }`；
  - 应用 `Cargo.toml` 增加 `[features] alipan-web = ["tauri-plugin-cloud-sync/alipan-web"]`。

- [ ] **Step 5: 实现 stub。** 在 `#[cfg(not(feature = "alipan-web"))]` 下：
  - `status` 返回 `DISABLED_STATUS`；
  - `pull`、`push`、`begin_auth`、`poll_auth`、`disconnect` 返回 `Err("Alipan web session is not enabled in this build")`。

  feature 打开时的真实实现在 Task 7 和 Task 8 中补上。本任务先让 feature 打开时同样走 stub，确保两种配置都能编译。

- [ ] **Step 6: 前端注册 `alipan_web`（文案原样使用）**

| 字段 | 值 |
| --- | --- |
| `label` | `"Alipan (web login)"` |
| `setupMessage` | `"Alipan web login is not enabled in this build. It is only available in personal builds."` |
| `authorizationNote` | `"Uses your Alipan web session. This is an unofficial personal-use option; Alipan may change or block it at any time. Sign in again if the session expires."` |
| `connectLabel` | `"Open Alipan web login"` |
| `reconnectLabel` | `"Sign in to Alipan web again"` |
| `disconnectLabel` | `"Disconnect Alipan web"` |
| `webviewInstruction` | `"Finish signing in to Alipan in the window that opened. Close it to cancel."` |

  把这些文案以及 Global Constraints 中的错误文案加入简体和繁体两份 messages。

- [ ] **Step 7: 运行 `$T`、不带 feature 的回归、上面的 vitest 以及 `pnpm typecheck`**，预期全部 PASS。
- [ ] **Step 8: Commit**：`git commit -m "feat(cloud-sync): register opt-in alipan_web provider"`

---

### Task 3: 协议常量与对象存储 URL 校验

**Files:**
- Create: `src/alipan_web/mod.rs`（目前只有 `pub(crate) mod protocol;`）
- Create: `src/alipan_web/protocol.rs`
- Modify: `src/alipan.rs`（`signed_url`）
- Modify: `src/lib.rs`（`#[cfg(feature = "alipan-web")] mod alipan_web;`）

**Interfaces:**
- Produces（`alipan.rs`）：
  - `pub(crate) const ALIPAN_OSS_SUFFIXES: &[&str] = &[".aliyuncs.com", ".alipan.com", ".aliyundrive.com"];`
  - `pub(crate) fn signed_url(value: &str, suffixes: &[&str]) -> Result<reqwest::Url, String>`
  - 原有调用点改为传 `ALIPAN_OSS_SUFFIXES`。
- Produces（`protocol.rs`，取值逐字来自协议文档）：

  | 常量 | 值 |
  | --- | --- |
  | `WEB_OSS_SUFFIXES` | `&[".aliyundrive.net", ".aliyuncs.com"]` |
  | `OSS_REFERER` | `"https://www.alipan.com/"` |
  | `API_HOSTS` | `&["api.aliyundrive.com", "user.aliyundrive.com", "api.alipan.com", "user.alipan.com"]` |
  | `LOGIN_HOSTS` | `&["www.alipan.com", "auth.alipan.com", "passport.alipan.com"]` |
  | `LOGIN_URL` | `"https://www.alipan.com/sign/in"` |
  | `TOKEN_STORAGE_KEY` | `"token"` |
  | `TOKEN_FIELDS` | `&["access_token", "refresh_token", "user_id", "default_drive_id"]` |
  | `REFRESH_URL` | `"https://api.aliyundrive.com/token/refresh"` |
  | `USER_URL` | `"https://user.aliyundrive.com/v2/user/get"` |
  | `LIST_URL` | `"https://api.aliyundrive.com/adrive/v3/file/list"` |
  | `CREATE_URL` | `"https://api.aliyundrive.com/adrive/v2/file/createWithFolders"` |
  | `COMPLETE_URL` | `"https://api.aliyundrive.com/adrive/v2/file/complete"` |
  | `DOWNLOAD_URL` | `"https://api.aliyundrive.com/v2/file/get_download_url"` |
  | `REFRESH_REVOKED_CODE` | `"InvalidParameter.RefreshToken"` |
  | `SESSION_INVALID_CODES` | `&["AccessTokenInvalid", "UserDeviceOffline"]` |

  - `pub(crate) fn api_url(value: &str) -> Result<reqwest::Url, String>`：要求 HTTPS、无端口、无用户信息、主机精确等于 `API_HOSTS` 中某一项。

- [ ] **Step 1: 写失败测试（`alipan.rs` tests）**

```rust
#[test] fn rejects_ip_literals_and_honours_suffix_list() {
    assert!(signed_url("https://127.0.0.1/a", ALIPAN_OSS_SUFFIXES).is_err());
    assert!(signed_url("https://[::1]/a", ALIPAN_OSS_SUFFIXES).is_err());
    assert!(signed_url("https://cn-beijing-data.aliyundrive.net/a", ALIPAN_OSS_SUFFIXES).is_err());
}
```

  `protocol.rs` tests：

```rust
#[test] fn web_suffixes_accept_web_object_hosts() {
    assert!(crate::alipan::signed_url("https://cn-beijing-data.aliyundrive.net/x?sig=1", WEB_OSS_SUFFIXES).is_ok());
    assert!(crate::alipan::signed_url("https://api.aliyundrive.com/x", WEB_OSS_SUFFIXES).is_err());
    assert!(crate::alipan::signed_url("https://aliyundrive.net.evil.test/x", WEB_OSS_SUFFIXES).is_err());
}
#[test] fn api_url_requires_exact_allowlisted_host() {
    for u in [REFRESH_URL, USER_URL, LIST_URL, CREATE_URL, COMPLETE_URL, DOWNLOAD_URL] { assert!(api_url(u).is_ok(), "{u}"); }
    for bad in ["http://api.alipan.com/x", "https://api.alipan.com:8443/x", "https://evil.api.alipan.com/x", "https://u@api.alipan.com/x"] {
        assert!(api_url(bad).is_err(), "{bad}");
    }
}
```

  现有 `rejects_untrusted_signed_urls` 改为传 `ALIPAN_OSS_SUFFIXES`。

- [ ] **Step 2: 运行 `$T signed_url`、`$T api_url`**，预期编译失败。
- [ ] **Step 3: 实现。**
  - `signed_url` 新增一条检查：`url.host()` 为 `Host::Ipv4` 或 `Host::Ipv6` 时拒绝；
  - `api_url` 的主机比较用 `==`，不用后缀匹配。
- [ ] **Step 4: 运行 `$T` 与不带 feature 的回归**，预期 PASS。
- [ ] **Step 5: Commit**：`git commit -m "feat(cloud-sync): add alipan_web protocol allowlists"`

---

### Task 4: 凭据结构与会话刷新编排

**Files:**
- Modify: `src/alipan_web/mod.rs`
- Create: `src/alipan_web/session.rs`
- Modify: `src/lib.rs`（`Cloud` 增加 `#[cfg(feature = "alipan-web")] web_session: Mutex<()>`）

**Interfaces:**
- Produces（`mod.rs`）：
  - `#[derive(Clone, Serialize, Deserialize)] pub(crate) struct WebCredential { access_token, refresh_token, expires_at: u64, account, drive_id, device_id, #[serde(default)] signing_key: Option<String>, #[serde(default)] sync_folder_id: Option<String> }`。字段与设计 §3.4 一致，`refresh_token` 为 `String`；`signing_key` 本期始终为 `None`。**不派生 `Debug`**。
- Produces（`session.rs`）：
  - `pub(crate) enum RefreshError { Revoked, Transient(String) }`；
  - `pub(crate) struct Refreshed { access_token: String, refresh_token: String, expires_in: u64 }`；
  - `pub(crate) fn needs_refresh(c: &WebCredential, now: u64) -> bool`：判断 `c.expires_at <= now + 300`；
  - 核心编排函数：

    ```rust
    pub(crate) async fn fresh_credential<L, S, F, Fut>(
        lock: &Mutex<()>, load: L, save: S, refresh: F,
        account: Option<&str>, force: Option<&str>, now: u64,
    ) -> Result<WebCredential, String>
    where
        L: Fn() -> Result<Option<WebCredential>, String>,
        S: Fn(Option<&WebCredential>) -> Result<(), String>,
        F: Fn(WebCredential) -> Fut,
        Fut: Future<Output = Result<Refreshed, RefreshError>>
    ```

  - 便于 Cloud 调用的封装：
    - `Cloud::web_credentials(&self, account: Option<&str>, force: Option<&str>) -> Result<WebCredential, String>`：用 `SecretSlot::AlipanWeb` 和 `api::refresh`（Task 5）组装出上面的 `load` / `save` / `refresh`；
    - `pub(crate) const SESSION_EXPIRED: &str = "Alipan web session expired. Open web login to continue";`

`fresh_credential` 的行为：

1. 持锁后调用 `load()`。返回 `None` 时报 `"Connect Alipan web first"`。
2. 若 `account` 与凭据中的 `account` 不同，报 `"Cloud account changed. Reconnect to continue"`。
3. 若 `force.is_none() && !needs_refresh`，直接返回凭据。
4. 否则调用 `refresh`：
   - `Ok` → 更新 `access_token`、`refresh_token`，令 `expires_at = now + expires_in`，然后 **先 `save(Some(..))`**，保存成功后才返回；
   - `Revoked` → 调用 `save(None)` 后报 `SESSION_EXPIRED`；
   - `Transient(e)` → 报 `e`，**不调用 save**。
5. `force` 是调用方收到 401 时手上持有的 access_token。持锁后若 `load()` 返回的 `access_token` 与它不同，说明已被其他调用刷新，直接返回新凭据、不再刷新；相同则强制刷新。

- [ ] **Step 1: 写失败测试（`session.rs`，使用 `#[tokio::test(flavor = "current_thread")]`）**

```rust
// fixture: cred(expires_at) 构造一个 account="u1" 的 WebCredential
#[tokio::test] async fn valid_token_is_returned_without_refresh() { /* expires_at = now+3600; refresh 被调用即 panic */ }
#[tokio::test] async fn near_expiry_refreshes_and_saves_before_returning() {
    // expires_at = now+100; refresh 返回 ("a2","r2",7200)
    // 断言：save 收到 Some 且 access_token=="a2"、refresh_token=="r2"、expires_at==now+7200；返回值 access_token=="a2"
}
#[tokio::test] async fn save_failure_is_an_error_and_new_token_is_not_returned() {}
#[tokio::test] async fn revoked_refresh_clears_slot_and_reports_expired() {
    // 断言：save 收到 None；Err == SESSION_EXPIRED
}
#[tokio::test] async fn transient_refresh_failure_keeps_credential() {
    // 断言：save 未被调用；Err == "Cloud network request failed"
}
#[tokio::test] async fn account_mismatch_is_rejected_before_refresh() {}
#[tokio::test] async fn concurrent_callers_refresh_once() {
    // 两个 fresh_credential 并发（join!），共享 RefCell 存储，refresh 计数器 == 1，两者拿到相同 access_token
}
#[tokio::test] async fn forced_refresh_skips_when_another_caller_already_rotated() {
    // 存储中的 access_token=="a2"，force=Some("a1") → 不调用 refresh，返回 a2
}
```

- [ ] **Step 2: 运行 `$T session::`**，预期编译失败。
- [ ] **Step 3: 实现 `needs_refresh`、`fresh_credential`。** `Cloud::web_credentials` 在 Task 5 完成 `api::refresh` 后接上；本任务可以先写到使用一个 `todo!()` 前为止，并加 `#[allow(dead_code)]`。
- [ ] **Step 4: 运行 `$T session::`**，预期 8 个测试 PASS。
- [ ] **Step 5: Commit**：`git commit -m "feat(cloud-sync): serialize alipan_web token refresh"`

---

### Task 5: 控制面 API

**Files:**
- Create: `src/alipan_web/api.rs`
- Modify: `src/alipan_web/session.rs`（接上 `Cloud::web_credentials`）

**Interfaces:**
- Consumes：
  - `protocol::*`（Task 3）；
  - `WebCredential`、`Refreshed`、`RefreshError`、`fresh_credential`（Task 4）；
  - `Cloud::json`、`bounded`、`text`（现有）。
- Produces：
  - `pub(crate) fn authed(client: &reqwest::Client, c: &WebCredential, url: &str, body: &Value) -> Result<reqwest::RequestBuilder, String>`：先过 `api_url` 校验，再注入 `Authorization: Bearer`、`x-device-id`、`Content-Type: application/json`，不加其他头；
  - `pub(crate) async fn refresh<R>(cloud: &Cloud<R>, c: WebCredential) -> Result<Refreshed, RefreshError>`：`POST REFRESH_URL`，请求体 `{"refresh_token"}`，**不带** Authorization；`code == REFRESH_REVOKED_CODE` → `Revoked`；网络错误、TLS 中断和 5xx → `Transient("Cloud network request failed")`；其他 4xx → `Transient("Cloud request failed ({status})")`；成功时读取 `access_token`、`refresh_token`、`expires_in`；

  - `pub(crate) async fn user_info<R>(cloud: &Cloud<R>, c: &WebCredential) -> Result<(String /*account*/, String /*drive_id*/), String>`：返回 `(user_id, default_drive_id)`；
  - `pub(crate) async fn call<R>(cloud: &Cloud<R>, c: WebCredential, url: &str, body: Value) -> Result<(Value, WebCredential), String>`：发送 `authed` 请求；收到 401 且 `code` 属于 `SESSION_INVALID_CODES` 时，调用 `cloud.web_credentials(Some(&c.account), Some(&c.access_token))` 重试一次；第二次仍是 401 时返回 `SESSION_EXPIRED`。成功响应包括 200 和 201（`createWithFolders` 遇到同名时返回 201 + `exist: true`）；
  - 错误统一映射为 `"Cloud request failed ({status})"` 或 `SESSION_EXPIRED`，绝不包含响应体或 URL。

- [ ] **Step 1: 写失败测试（`api.rs`）**

```rust
#[test] fn authed_request_carries_session_headers_only_for_api_hosts() {
    let req = authed(&reqwest::Client::new(), &cred(), LIST_URL, &json!({})).unwrap().build().unwrap();
    assert_eq!(req.headers()["authorization"], "Bearer a1");
    assert_eq!(req.headers()["x-device-id"], "d0d0d0d0d0d0d0d0d0d0d0d0");
    for h in ["cookie", "x-signature", "referer"] { assert!(!req.headers().contains_key(h)); }
    assert!(authed(&reqwest::Client::new(), &cred(), "https://evil.test/x", &json!({})).is_err());
}
#[test] fn error_messages_never_echo_tokens() {
    // map_status(401/500, body 含 "a1") 的返回文本不包含 "a1" 与 "http"
}
#[test] fn user_info_uses_default_drive() {
    let v = json!({"user_id":"u1","default_drive_id":"d1","backup_drive_id":"b1","resource_drive_id":"r1","status":"enabled"});
    assert_eq!(parse_user_info(&v).unwrap(), ("u1".into(), "d1".into()));
    assert!(parse_user_info(&json!({"user_id":"u1"})).is_err());
}
#[test] fn refresh_classifies_revocation() {
    assert!(matches!(classify_refresh(400, &json!({"code":"InvalidParameter.RefreshToken"})), RefreshError::Revoked));
    assert!(matches!(classify_refresh(503, &json!({})), RefreshError::Transient(_)));
    assert!(matches!(classify_refresh(400, &json!({"code":"Other"})), RefreshError::Transient(_)));
}
#[test] fn refresh_request_has_no_authorization() {
    let req = refresh_request(&reqwest::Client::new(), "r1").build().unwrap();
    assert!(!req.headers().contains_key("authorization"));
    assert_eq!(req.url().as_str(), REFRESH_URL);
}
```

  三个纯函数便于测试：`parse_user_info(&Value) -> Result<(String,String),String>`、`classify_refresh(status: u16, body: &Value) -> RefreshError`、`refresh_request(client, refresh_token: &str) -> RequestBuilder`。

  测试夹具 `cred()`：`access_token = "a1"`，`device_id = "d0d0d0d0d0d0d0d0d0d0d0d0"`。

- [ ] **Step 2: 运行 `$T api::`**，预期编译失败。
- [ ] **Step 3: 实现上述函数，并把 `Cloud::web_credentials` 接到 `api::refresh`。**
- [ ] **Step 4: 运行 `$T`**，预期 PASS。
- [ ] **Step 5: Commit**：`git commit -m "feat(cloud-sync): add alipan_web control-plane client"`

---

### Task 6: 秒传哈希、proof_code 与 device id

**Files:**
- Create: `src/alipan_web/hashing.rs`

**Interfaces:**
- Produces：
  - `pub(crate) fn content_hash(content: &[u8]) -> String`：全量 SHA-1，**大写** hex；
  - `pub(crate) fn proof_code(access_token: &str, content: &[u8]) -> String`：协议 §6 的算法（已实测验证）：
    1. 取 `md5(access_token)` 的前 16 个 hex 字符，解析为 `u64`；
    2. `start = 该值 % len`（`len == 0` 时返回空串），`end = min(start + 8, len)`；
    3. 对 `content[start..end]` 做标准 Base64（带填充）；
  - `pub(crate) fn new_device_id() -> String`：24 位小写 hex（取 `uuid::Uuid::new_v4().simple()` 的前 24 位）。

  不实现 `pre_hash`（设计 §5.2）。

- [ ] **Step 1: 写失败测试**。参考向量由自造 token 计算，已用 Python 交叉验证：

```rust
#[test] fn content_hash_is_uppercase_sha1() { assert_eq!(content_hash(b"0123456789abcdef"), "FE5567E8D769550852182CDF69D74BB16DFF8E29"); }
#[test] fn proof_code_matches_reference_vector() { assert_eq!(proof_code("token-fixture", b"0123456789abcdef"), "MzQ1Njc4OWE="); }
#[test] fn proof_code_handles_empty_and_short_content() { assert_eq!(proof_code("t", b""), ""); assert_eq!(proof_code("t", b"abc"), "YWJj"); }
#[test] fn device_id_is_24_lower_hex() { let d = new_device_id(); assert_eq!(d.len(), 24); assert!(d.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))); }
```

- [ ] **Step 2: 运行 `$T hashing::`**，预期 FAIL。
- [ ] **Step 3: 实现。**
- [ ] **Step 4: 运行 `$T hashing::`**，预期 PASS。
- [ ] **Step 5: Commit**：`git commit -m "feat(cloud-sync): add alipan_web rapid-upload hashes"`

---

### Task 7: 快照 pull / push（CloudProvider 实现）

**Files:**
- Modify: `src/alipan.rs`（把列举、下载、选取快照的公共逻辑抽成 `pub(crate)` helper）
- Modify: `src/providers/alipan_web.rs`（feature 开启时的真实实现）

**Interfaces:**
- Consumes：`Cloud::web_credentials`、`api::call`、`hashing::*`、`signed_url(.., WEB_OSS_SUFFIXES)`、`protocol::OSS_REFERER`。
- Produces（从 `alipan.rs` 抽出，官方通道改为调用它们，行为不变）：
  - `pub(crate) async fn paginate<F, Fut>(fetch: F) -> Result<Vec<Value>, String>`，其中 `fetch(marker: String) -> Fut<Output = Result<Value, String>>`。负责 5,000 条上限和重复 marker 检测；
  - `pub(crate) fn verify_snapshot(name: &str, bytes: Vec<u8>) -> Result<String, String>`：校验 SHA-256 与文件名前缀、UTF-8；
  - `pub(crate) fn pull_candidates(items: Vec<Value>) -> Vec<Value>`：用 `snapshot_name` 过滤，要求 `type == "file"`、`status` 为 `available` 或缺省，并按哈希去重；
  - `pub(crate) const SYNC_FOLDER: &str = "Little-days-sync-v1";`
- `AlipanWeb` 的 `pull` / `push` 返回结构与官方通道一致：
  - `pull` → `{"account", "snapshots"}`；
  - `push` → `{"name"}`。

具体行为：

- **目录**：`CREATE_URL` 请求体 `{drive_id, parent_file_id: "root", name: SYNC_FOLDER, type: "folder", check_name_mode: "refuse"}`。200（新建）与 201 + `exist: true`（已存在）都返回 `file_id`，不需要先列举。得到的 id 写入 `WebCredential.sync_folder_id`，并在 `web_session` 锁内落盘。
- **下载**：调用 `DOWNLOAD_URL` 拿地址 → 用 `signed_url(url, WEB_OSS_SUFFIXES)` 校验 → `client.get(url).header(REFERER, OSS_REFERER).header("Range", "bytes=0-20971520")`。只能用 `cloud.client` 新建请求，不能复用 `authed`。
- **上传**：
  1. 去重（与 `ali_push` 相同）；
  2. 调用 `CREATE_URL`，请求体 `{drive_id, parent_file_id: folder, name, type: "file", check_name_mode: "refuse", size, part_info_list: [{part_number: 1}], content_hash, content_hash_name: "sha1", proof_code, proof_version: "v1"}`；
  3. 按 `classify_create` 分支：
     - `Rapid` → 结束；
     - `Upload` → 用 `oss_put` 把内容 `PUT` 到 `upload_url`，再调用 `COMPLETE_URL {drive_id, file_id, upload_id}`；
     - `NameExists` → 报 `"Cloud upload failed"`；
     - `ProofRejected` → 去掉 `content_hash`、`content_hash_name`、`proof_code`、`proof_version` 后重发一次，再按同样规则分支（第二次仍是 `ProofRejected` 时报错）。
- **限额**：pull 的 1,000 个快照、100 MiB 上限与 `ali_pull` 完全一致（直接复用 helper）。

- [ ] **Step 1: 写失败测试**

```rust
// alipan.rs
#[tokio::test] async fn paginate_rejects_marker_cycles_and_overflow() {}
#[test] fn verify_snapshot_rejects_checksum_mismatch() {}
#[test] fn pull_candidates_skip_partial_and_foreign_files() {
    // 输入含：合法 available、status="uploading"、type="folder"、"../x.json"、同哈希第二份 → 只剩 1 个
}
// providers/alipan_web.rs
#[test] fn object_storage_requests_carry_no_credentials() {
    let req = oss_get(&reqwest::Client::new(), "https://cn-beijing-data.aliyundrive.net/x?sig=1").unwrap().build().unwrap();
    assert_eq!(req.headers()["referer"], OSS_REFERER);
    for h in ["authorization", "cookie", "x-signature", "x-device-id"] { assert!(!req.headers().contains_key(h)); }
    assert!(oss_get(&reqwest::Client::new(), "https://evil.test/x").is_err());
}
#[test] fn object_storage_put_sends_no_headers_at_all() {
    let req = oss_put(&reqwest::Client::new(), "https://cn-beijing-data.aliyundrive.net/x?sig=1", b"test".to_vec()).unwrap().build().unwrap();
    assert!(req.headers().is_empty(), "{:?}", req.headers().keys().collect::<Vec<_>>()); // 尤其不能有 content-type 和 referer
}
#[test] fn create_response_classification() {
    // 协议 §5.3 的形状：
    // (200, {rapid_upload:true, file_id}) → Rapid
    // (200, {rapid_upload:false, file_id:"f", upload_id:"u", part_info_list:[{part_number:1, upload_url:"https://cn-beijing-data.aliyundrive.net/x"}]}) → Upload{..}
    // (201, {exist:true, file_id}) → NameExists
    // (400, {}) → ProofRejected
    // (200, {rapid_upload:false}) 缺 part_info_list → Err
}
#[test] fn folder_response_accepts_new_and_existing() {
    // folder_id(200, {file_id:"x", type:"folder"}) 与 folder_id(201, {exist:true, file_id:"x", type:"folder"}) 都返回 "x"；缺 file_id → Err
}
#[tokio::test] async fn pull_rejects_account_mismatch() {
    // fresh_credential(account=Some("other")) 经 web_credentials 路径 → Err 含 "Cloud account changed"
}
```

  为可测性抽出纯函数：
  - `oss_get(client, url: &str) -> Result<RequestBuilder, String>`：只加 `Referer` 和 `Range`；
  - `oss_put(client, url: &str, body: Vec<u8>) -> Result<RequestBuilder, String>`：`client.put(url).body(body)`，不加任何头；
  - `enum CreateOutcome { Rapid, Upload { file_id: String, upload_id: String, url: String }, NameExists, ProofRejected }`；
  - `classify_create(status: u16, body: &Value) -> Result<CreateOutcome, String>`；
  - `folder_id(status: u16, body: &Value) -> Result<String, String>`。

  `ProofRejected` 由 `api::call` 的 400 映射而来。为此 `call` 需要把非 2xx 的 `(status, code)` 以结构化错误返回给调用方，而不是直接转成字符串。实现方式：`api` 内部增加 `enum ApiError { Status(u16, Option<String>), Other(String) }`，对外只在 `providers/alipan_web.rs` 中转换成固定文案。

- [ ] **Step 2: 运行 `$T`**，预期新测试 FAIL。
- [ ] **Step 3: 重构 `alipan.rs`，让官方通道使用这些 helper；不带 feature 的回归必须 PASS。**
- [ ] **Step 4: 在 `providers/alipan_web.rs` 中实现 `status`、`pull`、`push`。**
  - `status`：`web_credentials(None, None)` 成功 → `{"configured":true,"connected":true,"account","expiresAt"}`；返回"未连接"或会话失效 → `{"configured":true,"connected":false}`。`status` 不触发会删除凭据以外的副作用。
- [ ] **Step 5: 运行 `$T` 与不带 feature 的回归**，预期 PASS。
- [ ] **Step 6: Commit**：`git commit -m "feat(cloud-sync): sync snapshots through alipan_web"`

---

### Task 8: 登录——回调解析、导航策略、桌面窗口、授权命令

**Files:**
- Create: `src/alipan_web/login.rs`
- Modify: `src/alipan_web/mod.rs`（`LoginPayload`、`WebLoginState`）
- Modify: `src/lib.rs`（`Cloud` 增加 `#[cfg(feature = "alipan-web")] web_login: Mutex<Option<login::Pending>>`）
- Modify: `src/providers/alipan_web.rs`（`begin_auth`、`poll_auth`、`disconnect`）

**Interfaces:**
- Produces（`mod.rs`）：
  - `pub(crate) struct LoginPayload { access_token, refresh_token, account, drive_id }`（分别来自 `access_token`、`refresh_token`、`user_id`、`default_drive_id`）；
  - `pub(crate) fn parse_payload(v: &Value) -> Result<LoginPayload, String>`：
    - 只接受 `{"token": {..}}`，不允许其他顶层键；
    - `token` 的键必须**恰好**等于 `TOKEN_FIELDS`；
    - 字符串非空、单值 ≤ 4096 字节、不含控制字符；
    - 任何违规都返回 `"Invalid web login data"`。
- Produces（`login.rs`）：
  - `pub(crate) enum Nav { Allow, Deny, Callback(String) }`；
  - `pub(crate) fn classify(url: &reqwest::Url) -> Nav`：回调主机为 `alipan-web-callback.invalid`，返回 fragment，超过 16 KiB 判为 `Deny`；其余按 HTTPS、默认端口、无用户信息、主机属于 `LOGIN_HOSTS` 判断；
  - `pub(crate) fn decode_callback(fragment: &str) -> Result<Value, String>`：先 percent-decode，再 JSON 解析；
  - `pub(crate) const INIT_SCRIPT: &str`：每 1000ms 检查一次，当 `location.hostname` 属于主站、且 `localStorage[TOKEN_STORAGE_KEY]` 解析后具备全部必需字段时，**只挑出白名单字段**组成 `{token}`，然后执行 `location.replace("https://alipan-web-callback.invalid/#"+encodeURIComponent(JSON.stringify(...)))`，并且只执行一次。不读取 `document.cookie`；
  - `pub(crate) struct Pending { expires: u64, state: WebLoginState }`，`pub(crate) enum WebLoginState { Waiting, Received(LoginPayload), Failed(String), Cancelled }`；
  - `pub(crate) fn begin<R>(app: &AppHandle<R>, cloud: &Cloud<R>) -> Result<Value, String>`，返回 `{"url": <登录页>, "expiresAt": now+600}`；
  - `pub(crate) async fn poll<R>(cloud: &Cloud<R>) -> Result<bool, String>`；
  - `pub(crate) fn close<R>(app: &AppHandle<R>)`。

`CloudProvider::begin_auth` 目前只接收 `&Cloud<R>`，桌面端开窗口需要 `AppHandle`。做法是给 `Cloud` 增加字段 `app: tauri::AppHandle<R>`，在 `init` 的 `setup` 中用 `app.clone()` 赋值。这样不用修改 trait 签名，官方 provider 也不受影响。

**桌面流程**（`#[cfg(not(any(target_os = "ios", target_os = "android")))]`）：
1. `begin` 关闭可能残留的旧窗口，重置 `web_login` 为 `Waiting`；
2. 用 `WebviewWindowBuilder::new(app, "alipan-web-login", WebviewUrl::External(login_url))` 建窗口，并设置：
   - `.incognito(true)`；
   - `.data_directory(app_cache_dir/"alipan-web-login")`；
   - `.initialization_script(INIT_SCRIPT)`；
   - `.on_navigation(...)`：`Callback(frag)` 时，执行 `decode_callback` 和 `parse_payload`，写入 `Received`（解析失败则写入一个携带错误的 `Failed` 状态），返回 `false`；`Deny` 时返回 `false`。不读取 Cookie。
3. 窗口 `on_window_event(Destroyed)` 时，若状态仍为 `Waiting`，改为 `Cancelled`。

**移动流程**（`#[cfg(any(target_os = "ios", target_os = "android"))]`）：
- `begin` 调用 `native.run_mobile_plugin("openWebLogin", {"url", "callbackHost", "initScript", "loginHosts"})`，立即返回；
- `poll` 调用 `pollWebLogin`，返回 `{"state": "waiting"|"done"|"cancelled"|"unsupported", "payload"?}`。其中 `unsupported` 映射为 Android WebView 过旧的文案。

**`poll` 的公共收尾**（桌面和移动都走这里）：
- `Waiting` 且超时 → 清除状态、关闭窗口，报 `"Web login expired"`；
- `Waiting` → 返回 `Ok(false)`；
- `Cancelled` → 清除状态，报 `"Web login was cancelled"`；
- `Failed(e)` → 清除状态、关闭窗口，报 `e`（即 `"Invalid web login data"`）；
- `Received(p)`：
  1. 由 `p` 构造临时 `WebCredential`：`expires_at = 0`，`signing_key = None`；`device_id` 沿用槽位中已有凭据的值，没有则用 `new_device_id()`；
  2. 用 `api::refresh` 立即轮换令牌，得到 `expires_in`。这样不需要解析网页端的 `expire_time`；
  3. 调用 `api::user_info`，校验返回的 `account` 与 `p.account` 一致，并以返回的 `default_drive_id` 为准；
  4. 持 `web_session` 锁执行 `save_secret(AlipanWeb, ..)`；
  5. 关闭窗口、清除状态，返回 `Ok(true)`。

  任一步失败都清除状态、关闭窗口并返回错误，**不覆盖已保存的凭据**（只有第 4 步会写存储）。

`disconnect`：执行 `close` → 清除 `web_login` → `save_secret(AlipanWeb, None)`。

- [ ] **Step 1: 写失败测试（`login.rs` 与 `mod.rs`）**

```rust
#[test] fn navigation_allows_only_login_hosts() {
    for ok in LOGIN_HOSTS { assert!(matches!(classify(&format!("https://{ok}/p").parse().unwrap()), Nav::Allow)); }
    for bad in ["http://www.alipan.com/", "https://www.alipan.com:444/", "https://evil.test/", "https://10.0.0.1/", "alipan://x", "https://u@www.alipan.com/"] {
        assert!(matches!(classify(&bad.parse().unwrap()), Nav::Deny), "{bad}");
    }
}
#[test] fn callback_is_intercepted_and_size_limited() {
    assert!(matches!(classify(&"https://alipan-web-callback.invalid/#abc".parse().unwrap()), Nav::Callback(f) if f == "abc"));
    let big = format!("https://alipan-web-callback.invalid/#{}", "a".repeat(16 * 1024 + 1));
    assert!(matches!(classify(&big.parse().unwrap()), Nav::Deny));
}
#[test] fn payload_rejects_tampering() {
    // 分别构造：缺 refresh_token、token 内额外键 "evil"、额外顶层键 "cookies"、空串、含 "\n"、超 4096 字节、非 JSON fragment
    // 每个都 Err("Invalid web login data")
}
#[test] fn payload_accepts_reference_shape() {
    let v = json!({"token":{"access_token":"a","refresh_token":"r","user_id":"u","default_drive_id":"d"}});
    let p = parse_payload(&v).unwrap(); assert_eq!((p.account.as_str(), p.drive_id.as_str()), ("u", "d"));
}
#[tokio::test] async fn cancelled_login_keeps_existing_credential() {
    // 预置 save 计数器；state=Cancelled → poll 结果 Err("Web login was cancelled")，save 未调用，state 被清空
}
#[tokio::test] async fn expired_login_reports_expired() {}
#[test] fn login_window_has_no_capability() {
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../capabilities")).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        assert!(!text.contains("alipan-web-login") && !text.contains("\"*\""));
    }
}
#[test] fn init_script_only_reads_allowlisted_fields() {
    assert!(INIT_SCRIPT.contains("alipan-web-callback.invalid"));
    assert!(!INIT_SCRIPT.contains("document.cookie"));
    for f in TOKEN_FIELDS { assert!(INIT_SCRIPT.contains(f)); }
}
```

  为了能测试 `poll` 的状态机，把它的核心抽成 `async fn settle(pending: &mut Option<Pending>, now: u64, finish: impl AsyncFnOnce(LoginPayload) -> Result<(), String>) -> Result<bool, String>`。测试注入 `finish`。

- [ ] **Step 2: 运行 `$T login::`**，预期编译失败。
- [ ] **Step 3: 实现 `parse_payload`、`classify`、`decode_callback`、`INIT_SCRIPT`、`settle`、桌面 `begin`/`close`，并接到 `AlipanWeb` 的 `begin_auth`、`poll_auth`、`disconnect`。**
- [ ] **Step 4: 运行 `$T` 与不带 feature 的回归**，预期 PASS。
- [ ] **Step 5: 手动冒烟（桌面）**：`pnpm tauri dev --features alipan-web`，选择 "Alipan (web login)" → 点击 "Open Alipan web login"，用测试账号登录。预期：
  - 窗口自动关闭，状态变为已连接；
  - 再试一次，中途关闭窗口，前端显示 "Web login was cancelled"，之前的连接状态不变。
- [ ] **Step 6: Commit**：`git commit -m "feat(cloud-sync): desktop web login for alipan_web"`

---

### Task 9: 前端 webview 授权分支

**Files:**
- Modify: `apps/app/src/features/little-days/sync/CloudSettings.tsx:36,48-62,80-91,117`
- Test: `apps/app/src/features/little-days/sync/CloudSettings.test.tsx`

**Interfaces:**
- Consumes：`beginAuthorization`、`pollAuthorization`、`disconnectProvider`（现有，签名不变）；`definition.webviewInstruction`（Task 2）。

改动要点：
- 把 `qr` 状态重命名为 `authorization`，类型不变。
- 连接按钮的显示条件 `definition.authorization === "qr"` 改为 `definition.authorization !== "system"`，第 117 行的断开按钮同样处理。
- `authorization` 非空时：
  - `qr` 分支保持原样；
  - `webview` 分支渲染 `<p role="status">{tr(definition.webviewInstruction ?? "")}</p>` 与 "Cancel" 按钮，不渲染 `<img>`。
- 取消时调用 `disconnectProvider`？**不调用**：那会删除已保存的凭据。改为只 `setAuthorization(null)`。原生窗口由 Rust 在 600 秒超时或用户关闭时清理。
- `webview` 模式下第一次轮询改为 1000ms 后执行（qr 模式仍是 3000ms）。

- [ ] **Step 1: 写失败测试**

```tsx
it("runs webview authorization without a QR code and finishes when native login completes", async () => {
  cloud.status.mockResolvedValue({configured:true,connected:false});
  render(<CloudSettings />);
  fireEvent.change(await screen.findByRole("combobox"), {target:{value:"alipan_web"}});
  cloud.begin.mockResolvedValue({url:"https://www.alipan.com/sign/in", expiresAt:Date.now()/1000+600});
  cloud.poll.mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  fireEvent.click(await screen.findByRole("button",{name:"Open Alipan web login"}));
  await screen.findByText(/Finish signing in to Alipan/);
  expect(screen.queryByRole("img")).not.toBeInTheDocument();
  expect(cloud.begin).toHaveBeenCalledWith("alipan_web");
  await screen.findByRole("button",{name:"Sign in to Alipan web again"}, {timeout:4000});
});
it("shows a cancelled web login as an error and allows retrying", async () => {
  // poll 抛 Error("Web login was cancelled") → role=alert 显示该文案；"Open Alipan web login" 按钮重新可用；disconnect 未被调用
});
it("shows the setup message when the build does not include web login", async () => {
  // status {configured:false} + 选择 alipan_web → 显示 "only available in personal builds"，无连接按钮
});
```

- [ ] **Step 2: 运行 `pnpm --filter @little-days/app exec vitest run src/features/little-days/sync/CloudSettings.test.tsx`**，预期新测试 FAIL，旧测试 PASS。
- [ ] **Step 3: 实现。**
- [ ] **Step 4: 运行同一命令，并执行 `pnpm check:ui && pnpm typecheck`**，预期全部 PASS。
- [ ] **Step 5: Commit**：`git commit -m "feat(sync): webview authorization flow in cloud settings"`

---

### Task 10: iOS 隔离登录（开发构建）

**Files:**
- Modify: `apps/app/src-tauri/plugins/cloud-sync/ios/Sources/CloudSyncPlugin.swift`

**Interfaces:**
- Consumes：Task 8 定义的 `openWebLogin` 参数，以及 `pollWebLogin` / `closeWebLogin` 返回形状。
- Produces：
  - `@objc openWebLogin(_:)`：立即 resolve；
  - `@objc pollWebLogin(_:)`：resolve `{"state": "waiting"|"done"|"cancelled", "payload": {...}?}`，`done` 或 `cancelled` 被读取一次后清空；
  - `@objc closeWebLogin(_:)`：关闭登录页。

实现要点：
- 在主线程用 `UIViewController` 模态展示 `WKWebView`，配置：
  - `WKWebsiteDataStore.nonPersistent()`；
  - `WKUserScript(source: initScript, injectionTime: .atDocumentStart, forMainFrameOnly: true)`；
  - 一个"取消"按钮，并实现 `presentationControllerDidDismiss`，两者都设置 `cancelled`。
- `decidePolicyFor navigationAction` 规则与 Rust `classify` 一致：主机属于 `loginHosts`、HTTPS、默认端口；
- 主机等于 `callbackHost` 时 `.cancel`，并执行：
  1. 解码 fragment；
  2. 把解码后的 JSON 原样作为 `payload` 交给 Rust（形状为 `{token}`，不读取 Cookie）；
  3. 设置 `done`，然后 dismiss。
- 白名单真正生效的地方在 Rust 的 `parse_payload`。Swift 只做初筛，不做最终信任判断。

- [ ] **Step 1: 运行 `pnpm build:ios:sim`**，确认 Task 8 的 Rust 移动分支能编译（此时 Swift 方法还没实现，运行时调用会被 reject）。
- [ ] **Step 2: 实现上述三个方法。**
- [ ] **Step 3: 运行 `pnpm build:ios:sim`**，预期编译通过。
- [ ] **Step 4: 模拟器冒烟**：用 `pnpm dev:ios:sim` 加 `--features alipan-web` 跑开发构建（`cloudSyncAvailable()` 在 DEV 下为 true）。依次验证：登录成功 → 已连接；点击取消 → 显示 "Web login was cancelled"；登录结束后主应用 WebView 的状态不受影响。
- [ ] **Step 5: Commit**：`git commit -m "feat(ios): isolated alipan_web login"`

---

### Task 11: Android Multi-Profile 隔离登录

**Files:**
- Create: `apps/app/src-tauri/plugins/cloud-sync/android/src/main/java/com/dds/cloudsync/WebLoginActivity.kt`
- Modify: `.../CloudSyncPlugin.kt`、`android/build.gradle.kts`、`android/src/main/AndroidManifest.xml`

**Interfaces:**
- 与 Task 10 相同的三个方法和返回形状。额外的状态值：`"unsupported"`。

实现要点：
- `build.gradle.kts` 增加 `implementation("androidx.webkit:webkit:1.12.1")`（取 Multi-Profile 稳定可用的最新版本）。
- `openWebLogin`：
  - 若 `!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)`，状态直接置为 `unsupported`，然后 resolve；
  - 否则启动 `WebLoginActivity`，通过 Intent 传入参数。
- `WebLoginActivity`：
  1. `ProfileStore.getInstance().getOrCreateProfile("little-days-alipan-web")`，再 `WebViewCompat.setProfile(webView, name)`；
  2. 用 `WebViewCompat.addDocumentStartJavaScript` 注入 `initScript`，限定到登录主机；
  3. `shouldOverrideUrlLoading` 规则与 Rust `classify` 一致，回调主机返回 `true` 并解析 fragment；
  4. 回调 fragment 解码后原样作为 `payload` 交给 Rust，不读取 Cookie；
  5. 返回键或关闭 → `cancelled`；
  6. `onDestroy` 时 `ProfileStore.getInstance().deleteProfile(name)`。
- **禁止**使用全局 `CookieManager.getInstance()` 及其清理方法（会影响主 WebView）。
- 结果通过插件中的同步静态持有者（`@Volatile` + `synchronized`）交给 `pollWebLogin`。

- [ ] **Step 1: 运行 `pnpm --filter @little-days/app tauri android build --debug --target aarch64`**，在实现前确认基线可以编译。
- [ ] **Step 2: 实现。**
- [ ] **Step 3: 再次运行该构建命令**，预期编译通过。
- [ ] **Step 4: 真机冒烟**（ARM64，`pnpm dev:android -- --features alipan-web`）：
  - 登录成功 → 已连接；
  - 返回键取消 → 显示 "Web login was cancelled"；
  - 主应用 WebView 状态（如语言和主题）不受影响；
  - 在低版本 WebView 模拟器上显示 "Alipan web login needs a newer Android System WebView"，且 `status` 不会显示已连接。
- [ ] **Step 5: Commit**：`git commit -m "feat(android): isolated alipan_web login with WebView profiles"`

---

### Task 12: 文档、全量验证与真机验收

**Files:**
- Modify: `docs/alipan-web-session-design.md`
  - 文档状态改为"已实现（个人构建，feature `alipan-web`）"；
  - 按真机验收结果更新 §3.3 的登录主机和 §5.3 的 OSS 后缀。
- Modify: `docs/alipan-web-protocol.md`：把 §9 未覆盖项的验收结果写回对应章节。
- Modify: `docs/cloud-sync.md`
  - "Planned proposals" 改为一个正式小节，说明启用命令、风险，以及已知限制（网页令牌会轮换，Android 需要 Multi-Profile，服务端可能开始强制设备签名）。
- Modify: `cloud-sync.config.example.json`：不改。本通道不需要任何配置值。

- [ ] **Step 1: 运行全量验证**：

```bash
pnpm check:ui && pnpm typecheck && pnpm test && pnpm build
cargo test --manifest-path apps/app/src-tauri/plugins/cloud-sync/Cargo.toml
cargo test --manifest-path apps/app/src-tauri/plugins/cloud-sync/Cargo.toml --features alipan-web
cargo test --manifest-path apps/app/src-tauri/Cargo.toml
```

  预期全部 PASS，失败数为 0。

- [ ] **Step 2: 泄漏检查。** `rg -n "access_token|refresh_token" apps/app/src` 预期无匹配；`rg -n "println!|eprintln!|dbg!|log::" apps/app/src-tauri/plugins/cloud-sync/src` 预期没有新增日志。

- [ ] **Step 3: 真机验收**（合成数据，测试账号，**不使用真实宝宝记录**），逐项记录结果：
  1. 桌面和 Android 两台设备登录同一测试账号 → 各自离线新建记录 → 重新联网 → 收敛；
  2. 两台设备离线编辑同一条记录 → 出现冲突 → 解决；
  3. 等待超过 2 小时，或手动把 `expires_at` 改小 → 自动刷新后同步成功；
  4. 在网页端退出登录，让 refresh_token 失效 → 显示 "Alipan web session expired..."，`status` 为未连接，记录不受影响；
  5. 用另一个测试账号重新登录 → 显示 "Cloud account changed"；
  6. Disconnect → 本机凭据被清除；官方 `alipan` 槽位中原有凭据不受影响。
  7. 逐项补测协议文档 §9 的未覆盖项：
     - 用密码或短信登录一次，记录新增的 iframe 主机；
     - 第 4 项实际返回的错误码；
     - 首次推送新快照时，带 `content_hash` 的创建响应形状；
     - 对象存储主机后缀。

- [ ] **Step 4: Commit**：`git commit -m "docs: document alipan_web provider"`
