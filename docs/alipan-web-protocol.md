# 阿里云盘网页端协议抓包记录

> **用途**：作为 [alipan-web-session-design.md](alipan-web-session-design.md) 与实现计划 Task 0 的产出，为 `alipan_web/protocol.rs` 的常量和测试样例提供依据。
>
> **采集时间**：2026-12-15
>
> **采集环境**：
> - 测试账号；Playwright 隔离浏览器上下文（Chromium）；
> - 网页端版本 `aliyun-drive-fe 6.8.12-web`（`X-Canary: client=web,app=adrive,version=v6.8.12`）。
>
> **脱敏与清理**：
> - 本文不含任何真实 token、cookie、签名、预签名 URL、用户或文件 ID；长度一律以 `str(n)` 表示。
> - 测试目录 `Little-days-protocol-probe` 已移入回收站；采集用的临时文件已删除。
>
> **时效**：这是非公开接口，随时可能变化。每一条结论都只代表采集当日的行为。

## 0. 对设计和计划的影响（结论先行）

| # | 发现 | 影响 |
| --- | --- | --- |
| 1 | 控制面接口**只需要** `Authorization: Bearer`，不需要 Cookie | 删除 `WebCredential.cookies`、`COOKIE_NAMES` 和桌面端 `cookies_for_url`；登录只需提取 localStorage |
| 2 | 当前**不强制** `x-signature`。不带签名、只带 Bearer 时，列举、创建、完成、下载地址等接口全部成功 | 设备签名降级为"按需启用"：§3 记录了完整算法，遇到签名相关错误码时再接入（见 §8） |
| 3 | `x-device-id` 取自 cookie `cna`（24 字符），**不是** `token.device_id`；随机值同样可用 | 由 App 自己生成并持久化 device id，不再从网页提取 |
| 4 | 1 KiB 文件用 `pre_hash` 不会触发 `PreHashMatched`；直接带 `content_hash` + `proof_code` 即可秒传 | 秒传改为一步：快照 ≤ 20 MiB，直接计算全量 SHA-1 |
| 5 | OSS 上传 `PUT` **不能带 `Content-Type`**，否则返回 403 `SignatureDoesNotMatch`；不需要 Referer | `oss_put` 测试需断言没有 `content-type` 头 |
| 6 | OSS 下载**必须带** `Referer: https://www.alipan.com/`，否则返回 400 `AuthorizationArgumentError` | 与设计 §5.3 一致 |
| 7 | 对象存储主机为 `cn-beijing-data.aliyundrive.net` | 网页通道的 OSS 白名单必须包含 `.aliyundrive.net` |
| 8 | refresh_token 无效时返回 HTTP 400、`code = InvalidParameter.RefreshToken` | `classify_refresh` 的 `Revoked` 判定依据 |
| 9 | 刷新会返回新的 refresh_token，但旧 refresh_token 和旧 access_token **当下仍可用** | 轮换不是即时作废，会话锁仍然保留（防止并发刷新产生分叉） |
| 10 | 用 `check_name_mode: "refuse"` 创建同名文件或目录时返回 **201 + `exist: true`** 和已有 `file_id`，不是错误 | `ensure_folder` 可以直接依赖它；push 遇到 `exist: true` 时视为名称冲突 |

---

## 1. 登录

### 1.1 导航主机

| 用途 | 主机 |
| --- | --- |
| 顶层页面 | `www.alipan.com`（`/sign/in` → `/sign/callback?code=…` → `/drive/home`） |
| 登录 iframe | `auth.alipan.com`（`/v2/oauth/authorize?client_id=…&redirect_uri=https://www.alipan.com/sign/callback&response_type=code&login_type=custom`） |
| 嵌套登录 iframe | `passport.alipan.com`（`/newlogin/qrcode/generate.do`、`/newlogin/qrcode/query.do` 轮询） |
| 子资源（不经过导航策略） | `g.alicdn.com`、`gw.alicdn.com`、`img.alicdn.com`，统计类 `*.mmstat.com`、`arms-retcode.aliyuncs.com` |

`LOGIN_HOSTS = ["www.alipan.com", "auth.alipan.com", "passport.alipan.com"]`

页面中出现过 `fourier.taobao.com` 的 JSONP 请求，已被页面自身的 CSP 拦截，不需要放行。用户名密码登录、短信验证等路径没有抓到，真机验收时如发现新的 iframe 主机再补充。

### 1.2 登录后的令牌交换（仅作记录，App 不需要调用）

1. `POST https://auth.alipan.com/v2/oauth/token_login`，请求体 `{"token": str(777)}`；
2. `POST https://api.aliyundrive.com/token/get`，请求体 `{"code": str(32), "loginType": str(6), "deviceId": str(24)}`，结果写入 localStorage `token`。

### 1.3 localStorage `token`（`TOKEN_STORAGE_KEY = "token"`）

```text
access_token: str(857)   JWT
refresh_token: str(32)
token_type: "Bearer"
expires_in: 7200
expire_time: str(20)     ISO-8601
user_id: str(32)
default_drive_id: str(7)
default_sbox_drive_id: str(7)
device_id: str(32)       不是 x-device-id
user_name / nick_name / avatar / role / status / domain_id / ...   不需要
```

`TOKEN_FIELDS = ["access_token", "refresh_token", "user_id", "default_drive_id"]`（白名单，四项都必需）

### 1.4 Cookie

登录后存在 `SESSIONID`、`cookie2`、`_samesite_flag_`（HttpOnly，`.alipan.com`），`XSRF-TOKEN`（`passport.alipan.com`），以及 `cna`、`t`、`_tb_token_`、`isg`、`tfstk` 等。**API 调用不需要其中任何一个**（§5 的 C2、E1 只带 Bearer 也成功）。

---

## 2. 公共请求头

网页端每个请求都会带：

```text
Authorization: Bearer <access_token>
x-device-id: <cookie cna，24 字符>      缺省时不带
X-Canary: client=web,app=adrive,version=v6.8.12
x-signature: <见 §3>                    会话就绪后带上；create/renew_session 例外
Content-Type: application/json
Referer: https://www.alipan.com/
```

服务端实测：只带 `Authorization` + `Content-Type` 即可（§5）。`x-device-id` 使用随机 24 位 hex 时同样成功。

主机（来自 bundle 的 `window.Global` 默认值，两套域名实测都可用）：

| 名称 | 默认值 | 等价主机 |
| --- | --- | --- |
| `pds_endpoint` / `sv_endpoint` | `https://api.aliyundrive.com` | `api.alipan.com` |
| `user_endpoint` | `https://user.aliyundrive.com` | `user.alipan.com` |
| `auth_endpoint` | `https://auth.alipan.com` | — |
| 其他（不使用） | `member.aliyundrive.com`、`bizapi.alipan.com`、`pdsapi.aliyundrive.com`、`open.aliyundrive.com` | — |

`API_HOSTS = ["api.aliyundrive.com", "user.aliyundrive.com", "api.alipan.com", "user.alipan.com"]`

---

## 3. 设备签名会话（当前未强制）

来自 bundle 中的 `genSignature` / `createSession` / `renewSession`：

- `app_id`：`window.Global.app_id` = `5dde4e1bdf9e4966b387ba58f4b3fdc3`（网页端公开常量）
- 私钥：secp256k1 随机私钥；`nonce` 从 0 开始，每次 renew +1，超过 `2147483647` 回到 0
- 被签名消息：`"{app_id}:{device_id}:{user_id}:{nonce}"`，UTF-8 编码后做 SHA-256
- 签名：secp256k1，recoverable，紧凑格式；编码为 `hex(r‖s)`（128 字符）+ `"0"` + 恢复 id（单个十进制数字）
- 建立会话：`POST https://api.aliyundrive.com/users/v1/users/device/create_session`
  - 请求头带 `x-signature`（nonce 0）；
  - 请求体 `{"deviceName": str, "modelName": str, "pubKey": str(130)}`，其中 `pubKey` 是未压缩公钥的 hex，以 `04` 开头；
  - 响应 `{"result": true, "success": true, "code": null, "message": null}`。
- 续期：`POST https://api.aliyundrive.com/users/v1/users/device/renew_session`，请求体 `{}`，请求头 `x-signature` 使用 nonce+1。网页端会话有效期约 23 小时（`828e5 ms`）。
- 相关错误码：401 `UserDeviceOffline`（设备会话失效），401 `AccessTokenInvalid`。

---

## 4. 令牌刷新

网页端用的是：

- `POST https://api.aliyundrive.com/token/refresh`
- 请求体 `{"refresh_token": "<str(32)>"}`
- 不需要 Authorization

| 场景 | 结果 |
| --- | --- |
| 正常 | 200，返回完整 token 对象，字段同 §1.3 外加 `hlogin_url`、`user_data`；`expires_in = 7200`；`refresh_token` 已轮换 |
| 再次使用旧 refresh_token | **200**（采集时旧值没有立即作废） |
| 无效 refresh_token | **400**，`code = "InvalidParameter.RefreshToken"` |
| 刷新后旧 access_token | 仍然可用（直到原过期时间） |

等价接口：`POST https://auth.alipan.com/v2/account/token`，请求体 `{"refresh_token": …, "grant_type": "refresh_token"}`，200 可用。建议使用 `REFRESH_URL = https://api.aliyundrive.com/token/refresh`（与网页端一致）。

网页端把以下情况视为需要重新登录：`InvalidParameter.RefreshToken`、`AccessTokenInvalid`、401 `UserDeviceOffline`。

---

## 5. 文件接口

以下接口统一使用 `POST`、JSON 请求体。表中"无签名"表示实测只带 Bearer 也成功。

| 常量 | URL | 无签名 |
| --- | --- | --- |
| `USER_URL` | `https://user.aliyundrive.com/v2/user/get`，请求体 `{}` | ✅ |
| `LIST_URL` | `https://api.aliyundrive.com/adrive/v3/file/list` | ✅ |
| `CREATE_URL` | `https://api.aliyundrive.com/adrive/v2/file/createWithFolders` | ✅ |
| `COMPLETE_URL` | `https://api.aliyundrive.com/adrive/v2/file/complete` | ✅ |
| `DOWNLOAD_URL` | `https://api.aliyundrive.com/v2/file/get_download_url` | ✅ |
| `TRASH_URL`（仅清理用） | `https://api.aliyundrive.com/v2/recyclebin/trash`，请求体 `{drive_id, file_id}` | 未单测 |

### 5.1 用户信息 `USER_URL`

响应中与本项目相关的字段：`user_id: str(32)`、`default_drive_id: str(7)`、`backup_drive_id: str(7)`、`resource_drive_id: str(10)`、`sbox_drive_id: null`、`status: "enabled"`。

本次采集使用 `default_drive_id`（与 `token.default_drive_id` 相同），根目录 `"root"` 列举、创建、上传全部成功。**决定：同步目录放在 `default_drive_id` 的 `root` 下**，不使用 `resource_drive_id`。设计 §4.2 中"优先 `backup_drive_id`"相应改为"使用 `default_drive_id`"。

### 5.2 列举 `LIST_URL`

- 请求：`{"drive_id", "parent_file_id", "limit": 100, "marker"?, "fields": "*"}`
- 响应：`{"items": [...], "next_marker": str}`。`limit: 1` 且还有剩余时返回非空 `next_marker`。
- `items[]` 中相关字段：`file_id: str(40)`、`name`、`type: "file"|"folder"`、`status: "available"`、`size`、`content_hash: str(40)`（大写 SHA-1）、`content_hash_name: "sha1"`、`parent_file_id`、`url` / `download_url`（文件才有）。

### 5.3 创建 `CREATE_URL`

**目录**：

```json
{"drive_id", "parent_file_id": "root", "name": "Little-days-sync-v1", "type": "folder", "check_name_mode": "refuse"}
```

- 新建 → 200，`{file_id, file_name, type: "folder", parent_file_id, ...}`；
- 同名已存在 → **201**，`exist: true`，`file_id` 为已有目录的 id。

**文件（普通上传）**：

```json
{"drive_id", "parent_file_id", "name", "type": "file", "check_name_mode": "refuse", "size": 1024, "part_info_list": [{"part_number": 1}]}
```

- 响应：`rapid_upload: false`、`file_id: str(40)`、`upload_id: str(32)`、`part_info_list[0].upload_url: str(~1150)`，另有 `internal_upload_url`（不使用）和 `signature_info.auth_type`；
- 同名已存在 → **201**，`exist: true`，没有 `part_info_list`。

**文件（秒传）**：在上面的请求体中增加：

```json
{"content_hash": "<大写 SHA-1>", "content_hash_name": "sha1", "proof_code": "<见 §6>", "proof_version": "v1"}
```

- 内容已存在 → 200，`rapid_upload: true`，`file_id`，`upload_id: str(42)`，**不需要上传和 complete**；
- `proof_code` 错误 → **400**；
- 只带 `pre_hash`（前 1 KiB 的 SHA-1）且内容重复 → 采集时**没有**返回 `PreHashMatched`，而是普通上传响应（1 KiB 文件）。网页端只有在已经计算出 `contentHash` 时才发送 `content_hash`，否则发送 `pre_hash`。
- **未验证**：带 `content_hash` 但内容在云端不存在时的响应。预期为普通上传响应（`rapid_upload: false` + `part_info_list`），实现时需要同时处理两种结果。

### 5.4 完成上传 `COMPLETE_URL`

- 请求：`{"drive_id", "file_id", "upload_id"}`
- 响应：`status: "available"`、`size`、`content_hash`（大写 SHA-1，与本地一致）、`crc64_hash`、`user_tags.device_id: str(24)`

### 5.5 下载地址 `DOWNLOAD_URL`

- 请求：`{"drive_id", "file_id"}`。未完成上传的 `file_id` 返回 400 `InvalidResource.File`。
- 响应：`url: str(~2186)`、`expiration`（ISO-8601）、`method: "GET"`、`size`、`content_hash`、`crc64_hash`；没有 `cdn_url`。
- 网页端对 `encrypt_url` / `streams_url` 有兜底逻辑，同步快照不会涉及。

---

## 6. 秒传 `proof_code`（`proof_version = "v1"`）

来自 bundle 的 `calculateProof`，并已用 §5.3 的秒传实测验证：

1. `h = md5_hex(access_token)`，取前 16 个 hex 字符，按 64 位无符号整数解析；
2. `start = size > 0 ? h % size : 0`，`end = min(start + 8, size)`；
3. `proof_code = base64_standard(content[start..end])`（带 `=` 填充）。

`content_hash` 是全量内容的 SHA-1，**大写** hex。

由于依赖 access_token，单元测试的参考向量只能用自造的 token 字符串计算。实现时可以用 Python 交叉验证：`int(hashlib.md5(t.encode()).hexdigest()[:16], 16) % len(c)`。

---

## 7. 对象存储

| 项目 | 结果 |
| --- | --- |
| 上传和下载主机 | `cn-beijing-data.aliyundrive.net`（HTTPS，默认端口） |
| 上传 `PUT upload_url` | 不需要 Referer 和任何认证头。**不能带 `Content-Type`**：curl 和 urllib 默认会加 `application/x-www-form-urlencoded`，导致 403 `SignatureDoesNotMatch`。清空该头后 200 |
| 下载 `GET url`（不带 Referer） | **400 `AuthorizationArgumentError`** |
| 下载 `GET url`（带 `Referer: https://www.alipan.com/`） | 200，内容 SHA-1 与上传一致 |
| 下载带 `Range: bytes=0-20971520` | 200，完整返回 1024 字节 |
| 跳转 | 未观察到 3xx |

`WEB_OSS_SUFFIXES = [".aliyundrive.net"]`

当前只观察到这一个后缀；保留 `.aliyuncs.com` 作为候选，真机验收时确认。`OSS_REFERER = "https://www.alipan.com/"`

---

## 8. 错误码汇总

| HTTP | code | 含义 | 处理 |
| --- | --- | --- | --- |
| 400 | `InvalidParameter.RefreshToken` | refresh_token 无效 | `RefreshError::Revoked`：清除槽位，要求重新登录 |
| 401 | `AccessTokenInvalid` | access_token 无效或过期 | 强制刷新一次，再失败则视为会话失效 |
| 401 | `UserDeviceOffline` | 设备签名会话失效（网页端如此处理） | 若出现，启用 §3 的设备会话；本期视为会话失效 |
| 400 | `InvalidResource.File` | 文件不存在或未完成 | 视为云端数据不完整，报错 |
| 400 | （proof 错误） | 秒传校验失败 | 回退为普通上传 |
| 403 | `SignatureDoesNotMatch`（OSS） | 预签名 URL 无效或过期，或带了 Content-Type | 重新创建上传 |
| 400 | `AuthorizationArgumentError`（OSS） | 下载缺少 Referer | 实现错误，不应出现 |

采集期间多次出现到 `api.aliyundrive.com` 的 TLS 握手中断（`UNEXPECTED_EOF`），重试即可恢复。控制面请求应按瞬时网络错误处理，并保留现有的退避策略。

---

## 9. 未覆盖项（真机验收时补充）

- 密码登录、短信验证、风控滑块等登录路径下的 iframe 主机；
- refresh_token 被服务端真正吊销后（例如网页端退出登录），刷新接口返回的错误码是否同样是 `InvalidParameter.RefreshToken`；
- 带 `content_hash` 且内容在云端不存在时，`CREATE_URL` 的响应形状；
- 服务端开始强制 `x-signature` 后，未签名请求的错误码；
- 非北京区域账号的对象存储主机后缀。
