# Little Days iOS 首发提审

## 构建与签名

使用 Xcode 27 构建时，在当前 Rust 工具链中安装 `llvm-tools`。Tauri 的 Swift 插件依赖该组件的 `llvm-objcopy` 导出原生符号。

```sh
rustup component add llvm-tools
```

1. 在 Apple Developer 注册正式 Bundle ID、后缀为 `.RecentRecord` 的 Widget ID，以及 `group.<正式 Bundle ID>` App Group。给两个 target 都启用该 App Group，并在 App Store Connect 创建对应 App 记录。
2. 使用 Apple Developer 团队和正式 Bundle ID 构建。用递增的数字更新 [iOS 配置](../apps/app/src-tauri/tauri.ios.conf.json) 中的 `bundleVersion` 后再归档。下面的值均由发布者填写。

   ```sh
   APPLE_DEVELOPMENT_TEAM='<Team ID>' LITTLE_DAYS_IOS_BUNDLE_ID='<正式 Bundle ID>' pnpm build:ios:store
   ```

3. 在归档中核对主 App、Widget、App Group、版本和签名。两者均须包含各自的 `PrivacyInfo.xcprivacy`，Release 主 App 不应包含用于调试的局域网权限。先在 Organizer 验证归档，再上传 App Store Connect。
4. 在 App Store Connect 完成加密出口问卷。当前构建通过系统 API 使用 HTTPS，并用 SHA-256 核对音频完整性。根据最终依赖与分发地区回答，按问卷结果设置申报字段或补交材料。

## 商店资料

- 设置公开支持邮箱 `VITE_SUPPORT_EMAIL` 后运行 `pnpm --filter @little-days/website build`，将 `apps/website/dist` 部署到公开 HTTPS 站点。确认 `/privacy.html` 和 `/support.html` 可匿名访问，支持页显示可用的联系方式，再填入 App Store Connect。
- App 面向家长和照护者。按 App Store Connect 问卷如实填写分级，按正式版实际数据流填写 App Privacy。本文和仓库中的隐私清单不能代替商店问卷。语音处理、用户主动打开的外部音频来源和系统备份行为在政策页面有说明。
- 可用简介为「记录宝宝的喂养、睡眠、换尿布和成长。按宝宝回看照护历史，换设备时可用备份文件迁移记录。」把截图和描述限制在提交构建里可用的功能。
- 使用虚构档案在 iPhone 和 iPad 上实际操作并截图。建议展示记录列表、新增记录、近期分析和备份。真机验证相机、照片及语音权限被拒绝后的输入路径，以及内置音频在锁屏后的播放和停止。

## 审核备注

Little Days is a caregiving journal for parents and caregivers. No account or demo credentials are required.

1. On first launch, add a sample child using any name and a past birth date.
2. Open Records and add a feeding or sleep entry. Open Analysis to review the entries.
3. Open Profile → Backup and restore to export or restore a local backup. Profile → Privacy policy opens the policy even when offline.
4. Open the player and select an included track. It can continue playing when backgrounded or locked, and stops when paused or when its sleep timer ends. Camera, photos and dictation are optional. Basic recording works with these permissions declined.

首发 iOS 包使用单机记录和手动备份。云同步保留给开发构建验证。自定义网络音频仅可播放，内置授权音频可离线保存。
