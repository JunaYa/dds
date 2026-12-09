# Little Days Monorepo

使用仓库的 Node 和 pnpm 版本，首次运行 `pnpm install --frozen-lockfile`。

| 发布对象 | 路径 | 本地运行 | 发布产物或入口 |
| --- | --- | --- | --- |
| 记录应用 | `apps/app/` | `pnpm dev` 或 `pnpm dev:desktop` | Web 产物在 `apps/app/dist/`；原生沿用现有 Tauri 签名和构建命令 |
| 官网 | `apps/website/` | `pnpm dev:website`，端口 5174 | `pnpm --filter @little-days/website build`，将 `apps/website/dist/` 部署到静态站点 |
| 服务 | `apps/server/` | `pnpm dev:server`，端口 8787 | 部署 `apps/server/`，运行 `node server.mjs`，用 `GET /healthz` 探测进程 |
| CLI | `apps/cli/` | `pnpm cli --help` | 在 `apps/cli/` 用 `npm pack` 打包，安装生成的 tarball 后提供 `little-days` |
| 共用库 | `packages/` | 由各应用通过 workspace 依赖导入 | 保留各包公开导出 |

- `pnpm build:all` 构建所有 workspace 发布对象。原生安装包仍按目标平台单独构建。服务和 CLI 直接运行 ES 模块，构建步骤检查各自入口的语法。
- 主应用的前端、Tauri 工程、Vite 配置和平台脚本均由 `apps/app/` 管理。根目录的 `pnpm dev`、`pnpm tauri`、`pnpm build:ios` 和 `pnpm build:android` 会转发给该 workspace。
- 原生产物路径以 `apps/app/src-tauri/` 为起点。本机云同步配置仍放在仓库根目录的 `cloud-sync.config.local.json`。
- `pnpm test` 检查现有应用，`pnpm test:apps` 检查服务和 CLI。
- 官网构建前可设置 `VITE_DOWNLOAD_URL` 为公开发行页或商店页面的 HTTPS 地址。配置后官网显示下载入口。
- 服务默认只监听回环地址，部署时可按宿主要求设置 `HOST` 和 `PORT`。目前只提供健康检查，记录继续保存在应用现有的存储中。
- 服务启动后可用 `pnpm cli status` 验证。远程环境用 `pnpm cli status --server https://你的服务地址` 或设置 `LITTLE_DAYS_SERVER_URL`。
- CLI 当前通过本地 tarball 验收。公开发布时确认 npm scope、版本和发布凭据，再在发行分支启用公开发布。域名、服务宿主和应用商店配置由各发布环境提供。

iOS 和 Android 的本地安装命令见 [项目 README](../README.md)。
