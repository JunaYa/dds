# 首页恢复入口与云同步首次关联 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 首次关联云同步时先只读预览云端，让用户选择合并/新建/云端覆盖后再生成同步状态；首页无孩子时提供「从云端同步」「从备份文件恢复」入口。

**Architecture:** 新增纯函数模块 `sync/join.ts` 负责预览数据与初始同步状态的计算；`SyncProvider` 用 `preview()` + `join()` 取代 `enable()`，在 `join` 之前不 push、不写 binding；`CloudSettings` 的开启区改为「下一步 → 选择页（`CloudJoin.tsx`）→ 确认」；`App.tsx` 首页加入口。

**Tech Stack:** React + TypeScript, zod, vitest + Testing Library, Tauri invoke（已 mock）。

**Spec:** `docs/superpowers/specs/2026-12-17-cloud-restore-onboarding-design.md`

## Global Constraints

- 在用户确认（`join`）之前，不得调用 `push`，不得写入 `little-days.cloud-binding`。
- UI 只用 `@vita/ui/*` 共享组件（`Button`、`NativeSelect`、`NativeInput`）；遵守 `AGENTS.md` 与 `docs/conventions/design.md`。
- 每条新文案同时加入 `i18n/messages.ts`（简体）和 `i18n/messages.zh-TW.ts`（繁体，类型要求键完全一致），英文原文即键。
- 有运行中计时器（`data.session`）时禁止确认关联。
- 覆盖模式前必须把当前工作区写入恢复备份 `RECOVERY_KEY`（`little-days.before-import.v1`），使「导入与导出」页可导出/还原。
- 验证命令：`pnpm check:ui`、`pnpm typecheck`、`pnpm test`（均在仓库根目录）。

## Review Focus

1. 已有用户合并模式下，本机未改动的默认记录类型 vs 云端被改过的同 ID 类型：期望云端版本生效，不出现冲突提示。→ Task 1 测试 `keeps cloud-customized default types`。
2. 新用户（本机无孩子、无记录）关联到有数据的云端：期望直接得到云端数据，不出现类型冲突、不产生本机版本。→ Task 2 测试 `joins a fresh device by adopting cloud data`。
3. 预览后、确认前本机数据被修改：期望拒绝并提示重新预览，本机数据与 binding 不变。→ Task 2 测试 `rejects a stale preview`。
4. 两个本机孩子选同一个云端孩子：期望无法确认（`planCloudJoin` 抛错，UI 显示提示）。→ Task 1 测试 `rejects two local children merged into one cloud child`。
5. 云端状态自身含未解决冲突：期望预览仍能列出孩子，关联后进入现有冲突处理。→ Task 1 测试 `lists cloud children from conflicted state`。

---

### Task 1: `sync/join.ts` 纯函数

**Files:**
- Create: `apps/app/src/features/little-days/sync/join.ts`
- Test: `apps/app/src/features/little-days/sync/join.test.ts`

**Interfaces:**
- Consumes: `mergeStates`, `trackChanges`, `materialize`, `canonical`, `emptyState`（`sync/engine.ts`）；`defaultTypes`, `emptyWorkspace`, `Workspace`, `Child`（`domain/model.ts`）；`SyncState`（`sync/schema.ts`）。
- Produces:
  - `type CloudChild = { id: string; name: string; birthday: string; records: number }`
  - `type JoinChoice = { mode: "merge"; targets: Record<string, string> } | { mode: "replace" }` —— `targets[localChildId]` 为云端孩子 ID，`""` 或缺省表示作为新孩子保留。
  - `combineRemote(snapshots: SyncState[]): SyncState` —— 依次 `mergeStates`，空数组返回 `emptyState()`。
  - `cloudChildren(remote: SyncState): CloudChild[]` —— 每个 children 条目取 `versions[0].value`（非 null），记录数按 records 条目 `versions[0].value.child` 统计；不调用 `materialize`（冲突时也可用）。
  - `defaultTargets(local: Workspace, cloud: CloudChild[]): Record<string, string>` —— 同 ID 优先；否则姓名（trim 后）+ 生日完全一致且该云端孩子未被占用；否则 `""`。
  - `isFreshWorkspace(local: Workspace): boolean` —— 无孩子、无记录、无用品。
  - `planCloudJoin(local: Workspace, remote: SyncState, actor: string, choice: JoinChoice): { workspace: Workspace; state: SyncState }` —— `workspace.sync === state`；`syncOwner` 由调用方设置。

- [ ] **Step 1: 写失败测试**（`join.test.ts`，用 `trackChanges(null, cloudWs, "cloud-actor")` 构造远端状态）

  - `merges a local child into the chosen cloud child`：本机孩子 `a`（2 条记录）→ targets `{a: "c"}`；断言 `workspace.children.map(c=>c.id)` 等于 `["c"]`，两条记录 `child === "c"` 且 ID 不变，云端孩子姓名保持云端值，`state.entries` 中无 `children/a` 条目。
  - `keeps a local child as a new profile`：targets `{}` → 孩子为 `a` 与 `c` 两个。
  - `rejects two local children merged into one cloud child`：targets `{a:"c", b:"c"}` → `toThrow()`。
  - `rejects a target that is not a cloud child`：targets `{a:"zzz"}` → `toThrow()`。
  - `keeps cloud-customized default types`：云端把默认类型首项名改为 `"Custom"`；本机类型为 `defaultTypes()`；合并后 `conflicts(state)` 长度 0，且该类型名为 `"Custom"`。
  - `replace adopts cloud data only`：`{mode:"replace"}` → `workspace.children` 等于云端孩子，`workspace.records` 等于云端记录，`state` 的 `clock` 不含 `actor`，`workspace.session` 为 `null`。
  - `defaultTargets prefers same id, then name and birthday`：本机 `{id:"c"}` 与 `{id:"x", name:" Mia ", birthday:"2026-01-01"}`，云端 `c` 与 `{id:"m", name:"Mia", birthday:"2026-01-01"}` → `{c:"c", x:"m"}`；生日不同 → `""`。
  - `lists cloud children from conflicted state`：用两个 actor 对同一孩子并发改名后 `mergeStates`，`cloudChildren` 仍返回 1 个孩子，记录数正确。
  - `combineRemote of nothing is empty`：`combineRemote([])` 等于 `emptyState()`。

- [ ] **Step 2: 运行确认失败**

  Run: `pnpm --filter @little-days/app exec vitest run src/features/little-days/sync/join.test.ts`
  Expected: FAIL（模块不存在）

- [ ] **Step 3: 实现 `join.ts`**

  `planCloudJoin` 合并模式算法（其余函数由签名与测试决定）：
  1. 校验 targets：每个非空目标必须在 `cloudChildren(remote)` 中，且不重复，否则 `throw Error("Choose a different cloud child for each local child.")`。
  2. `mapped = structuredClone(local)`：移除被合并的本机孩子；记录 `child` 按 targets 改写；`mapped.child = targets[local.child] || local.child`。
  3. 计算本机要跟踪的工作区 `tracked = { ...mapped, types: mapped.types.filter(t => !(remote 有 types/t.id 条目 && canonical(t) === canonical(defaultTypes() 中同 ID))) }`。
  4. `state = mergeStates(remote, trackChanges(null, tracked, actor))`。
  5. 返回 `{ state, workspace: materializeOrKeep(mapped, state) }` —— `materialize` 抛错（冲突）时返回 `{ ...mapped, sync: state }`，交给现有冲突处理。

  替换模式：`state = remote`；`workspace = materializeOrKeep({ ...emptyWorkspace(), session: null }, remote)`，冲突时用 `cloudChildren` 无法还原完整数据，因此此时同样回退为 `{ ...emptyWorkspace(), sync: remote }`（下一次 `sync()` 会给出冲突提示）。

- [ ] **Step 4: 运行确认通过**（同 Step 2 命令，Expected: PASS）

- [ ] **Step 5: Commit**

  ```bash
  git add apps/app/src/features/little-days/sync/join.ts apps/app/src/features/little-days/sync/join.test.ts
  git commit -m "feat(cloud-sync): plan first-time cloud join with child mapping"
  ```

### Task 2: `SyncProvider` 的 `preview` / `join`

**Files:**
- Modify: `apps/app/src/features/little-days/sync/SyncProvider.tsx`（替换 `enable`，约 78-95 行）
- Modify: `apps/app/src/features/little-days/sync/SyncContext.ts`
- Modify: `apps/app/src/features/little-days/storage/workspace.ts`（新增 `saveRecoveryCopy`）
- Test: `apps/app/src/features/little-days/sync/SyncProvider.test.tsx`

**Interfaces:**
- Consumes: Task 1 全部导出。
- Produces（`SyncContext.ts`）：
  - `type JoinPreview = { provider: Provider; account: string; remote: SyncState; cloudChildren: CloudChild[]; raw: string | null }`
  - `SyncController` 去掉 `enable`，新增 `preview: (provider: Provider) => Promise<JoinPreview | null>`（失败时设置 `error` 并返回 `null`）与 `join: (preview: JoinPreview, choice: JoinChoice) => Promise<boolean>`。
  - `storage/workspace.ts`：`saveRecoveryCopy(workspace: Workspace): void` —— 写 `RECOVERY_KEY`，格式与 `saveImportWorkspace` 相同。

- [ ] **Step 1: 写失败测试**（沿用文件现有 mock；`cloud.status` 返回 `{configured:true,connected:true,account:"test"}`；每个测试先 `localStorage.removeItem("little-days.cloud-binding")` 并让 `data` 不带 `sync`/`syncOwner`）

  - `preview reads the cloud without uploading or binding`：`pull` 返回一个含孩子 `c` 的状态；`preview("icloud")` 结果 `cloudChildren[0].id === "c"`；`push` 未调用；binding 为 null；`acceptSync` 未调用。
  - `join merges the chosen child and then uploads`：preview 后 `join(p, {mode:"merge", targets:{baby:"c"}})` 返回 `true`；`data.children` 只有 `c`；`data.syncOwner === "icloud:test"`；binding 被写入；等到 `push` 被调用后，其 state 中无 `children/baby` 条目。
  - `joins a fresh device by adopting cloud data`：`data = emptyWorkspace()`；云端把某默认类型改名；join `{mode:"replace"}` 后 `data.children` 为云端孩子，`conflicts(data.sync!)` 长度 0，`Object.keys(data.sync!.clock)` 不含新 actor。
  - `replace saves a recovery copy first`：join `{mode:"replace"}` 后 `loadRecovery()!.workspace.children[0].id === "baby"`。
  - `rejects a stale preview`：preview 后修改 `raw`（模拟本机编辑），join 返回 `false`，`error` 匹配 `/Review again/`，binding 为 null，`push` 未调用。
  - `refuses to join while a timer runs`：`data.session` 设为一个有效 session（或 `cloud.app.session` 非 null），join 返回 `false`，未写 binding。
  - 把现有 iOS 用例中的 `enable("icloud")` 改为 `preview("icloud")`，断言保持不变（返回 `null`，未调用 status/pull/push）。

- [ ] **Step 2: 运行确认失败**

  Run: `pnpm --filter @little-days/app exec vitest run src/features/little-days/sync/SyncProvider.test.tsx`
  Expected: FAIL（`preview` 不存在）

- [ ] **Step 3: 实现**

  - `preview`：检查 `cloudSyncAvailable()`、`working.current`；`cloudStatus` 取账号；`pull` → `combineRemote`；返回 `{ provider, account, remote, cloudChildren: cloudChildren(remote), raw: latest.current.syncSnapshot().raw }`。
  - `join`：若 `latest.current.session` 或 `snapshot.data.session` 非空 → `setError("Finish the current timer before syncing.")` 返回 `false`；若 `snapshot.raw !== preview.raw` → `setError("Records changed on this device. Review again.")` 返回 `false`；生成新 actor 并写 `little-days.sync-device`（同原 `enable`）；`replace` 模式先 `saveRecoveryCopy(snapshot.data)`；`planCloudJoin` → `acceptSync({ ...workspace, syncOwner: owner }, snapshot.raw)`；写 binding、`generation.current++`、`nextAttempt.current = 0`、`setBinding`；`planCloudJoin` 抛错时 `setError(message)` 返回 `false`。

- [ ] **Step 4: 运行确认通过**（同 Step 2，Expected: PASS）

- [ ] **Step 5: Commit**

  ```bash
  git add apps/app/src/features/little-days/sync apps/app/src/features/little-days/storage/workspace.ts
  git commit -m "feat(cloud-sync): preview cloud data before the first upload"
  ```

### Task 3: 关联选择页与 `CloudSettings` 流程

**Files:**
- Create: `apps/app/src/features/little-days/sync/CloudJoin.tsx`
- Modify: `apps/app/src/features/little-days/sync/CloudSettings.tsx`（`enableSyncSection`，约 192-213 行）
- Modify: `apps/app/src/features/little-days/i18n/messages.ts`, `i18n/messages.zh-TW.ts`
- Modify: 样式放在 `CloudSettings` 现有样式所在文件（`grep -rn "cloud-actions" apps/app/src` 定位）
- Test: `apps/app/src/features/little-days/sync/CloudSettings.test.tsx`

**Interfaces:**
- Consumes: Task 2 的 `preview`、`join`、`JoinPreview`；Task 1 的 `defaultTargets`、`planCloudJoin`、`isFreshWorkspace`、`JoinChoice`。
- Produces: `CloudJoin({ preview, onDone, onCancel }: { preview: JoinPreview; onDone: () => void; onCancel: () => void })`。`CloudSettings` 新增可选 prop `onJoined?: () => void`（Task 4 使用）。

文案（键 → 简体 / 繁体）：

| 键 | 简体 | 繁体 |
|---|---|---|
| `Next` | 下一步 | 下一步 |
| `Checking cloud data…` | 正在读取云端数据… | 正在讀取雲端資料… |
| `The cloud has no data yet. Records you create on this device will be uploaded.` | 云端还没有数据。之后在本机创建的记录会上传到云端。 | 雲端還沒有資料。之後在本機建立的紀錄會上傳到雲端。 |
| `Restore from cloud` | 从云端恢复 | 從雲端恢復 |
| `Both this device and the cloud have child profiles. Choose how to combine them.` | 本机和云端都有孩子档案，请选择如何合并。 | 本機和雲端都有孩子檔案，請選擇如何合併。 |
| `Merge this device’s data into the cloud` | 合并本机数据到云端 | 合併本機資料到雲端 |
| `Use cloud data and replace this device’s data` | 使用云端数据，替换本机数据 | 使用雲端資料，取代本機資料 |
| `Merge into {name} · {birthday}` | 合并到 {name} · {birthday} | 合併到 {name} · {birthday} |
| `Keep as a new child` | 作为新孩子保留 | 保留為新孩子 |
| `{records} records` | {records} 条记录 | {records} 筆紀錄 |
| `This device’s data is saved as a recovery backup first. You can export or restore it in Import and export.` | 本机数据会先保存为恢复备份，可在「导入与导出」中导出或还原。 | 本機資料會先儲存為復原備份，可在「匯入與匯出」中匯出或還原。 |
| `I confirm replacing this device’s data.` | 我确认替换本机数据。 | 我確認取代本機資料。 |
| `Choose a different cloud child for each local child.` | 每个本机孩子请选择不同的云端孩子。 | 每個本機孩子請選擇不同的雲端孩子。 |
| `Records changed on this device. Review again.` | 本机数据已变更，请重新确认。 | 本機資料已變更，請重新確認。 |
| `Start sync` | 开始同步 | 開始同步 |

- [ ] **Step 1: 写失败测试**（`CloudSettings.test.tsx`，沿用现有 mock 方式，mock `useCloudSync` 返回含 `preview`/`join` 的对象）

  - `shows the merge choices when both sides have children`：已连接且已解锁，点击「下一步」后出现两个单选项；本机孩子行的下拉默认选中同名同生日的云端孩子；点「开始同步」调用 `join(preview, {mode:"merge", targets:{...}})`。
  - `replace requires confirmation`：选「使用云端数据…」后「开始同步」禁用，勾选确认后可用，调用参数为 `{mode:"replace"}`。
  - `duplicate targets block start`：两个本机孩子选同一云端孩子 → 出现 `role="alert"` 提示 `Choose a different cloud child…`，「开始同步」禁用。
  - `fresh device restores without choices`：本机 `emptyWorkspace()`、云端有孩子 → 点击「下一步」后直接调用 `join(..., {mode:"replace"})`，并调用 `onJoined`。
  - `empty cloud keeps the existing upload confirmation`：云端无孩子、本机有孩子 → 显示原确认复选框，勾选后「开始同步」调用 `join(..., {mode:"merge", targets:{}})`。
  - `empty cloud on a fresh device explains and still enables`：显示 `The cloud has no data yet…`，「开始同步」调用 `join(..., {mode:"merge", targets:{}})`。

- [ ] **Step 2: 运行确认失败**

  Run: `pnpm --filter @little-days/app exec vitest run src/features/little-days/sync/CloudSettings.test.tsx`
  Expected: FAIL

- [ ] **Step 3: 实现**

  - `enableSyncSection`：未预览时显示原提示与「下一步」按钮（禁用条件同原「开启自动同步」，去掉复选框依赖）；点击后 `preview(provider)`，busy 时显示 `Checking cloud data…`。
  - 根据 `preview.cloudChildren.length` 与 `isFreshWorkspace(data)` 分四支（见 spec 第 2 节）；新设备 + 云端有数据时直接 `join(p, {mode:"replace"})`，成功调用 `onJoined?.()`。
  - 两边都有孩子时渲染 `CloudJoin`：用 `defaultTargets` 初始化；每次渲染调用 `planCloudJoin(data, preview.remote, "preview", choice)` 包在 try 中，用于禁用按钮与显示错误；`fieldset` + `NativeInput type="radio"`、每个本机孩子一个 `NativeSelect`（选项为每个云端孩子 `Merge into {name} · {birthday}`，附 `{records} records`，外加 `Keep as a new child`）。
  - `join` 返回 `true` 后清空本地 preview 状态并调用 `onJoined?.()`；返回 `false` 时保留界面（错误由 `sync.error` 显示）。

- [ ] **Step 4: 运行确认通过**（同 Step 2；再运行 `pnpm check:ui` 与 `pnpm typecheck`，Expected: 无错误）

- [ ] **Step 5: Commit**

  ```bash
  git add apps/app/src/features/little-days
  git commit -m "feat(cloud-sync): choose how to combine local and cloud children"
  ```

### Task 4: 首页「已有数据？」入口

**Files:**
- Modify: `apps/app/src/features/little-days/App.tsx`（无孩子分支，约 28-75 行）
- Modify: i18n 两个文件；onboarding 样式所在文件（`grep -rn "onboarding-settings-link" apps/app/src --include=*.css` 定位）
- Test: `apps/app/src/features/little-days/App.test.tsx`

**Interfaces:**
- Consumes: Task 3 的 `CloudSettings` `onJoined` prop；`cloudSyncAvailable()`（`sync/providers.ts`）；`useApp().setPage`。

文案：

| 键 | 简体 | 繁体 |
|---|---|---|
| `Already have data?` | 已有数据？ | 已有資料？ |
| `Sync from cloud` | 从云端同步 | 從雲端同步 |
| `Restore from a backup file` | 从备份文件恢复 | 從備份檔案恢復 |

- [ ] **Step 1: 写失败测试**（`App.test.tsx`）

  - `onboarding offers cloud and backup restore`：`cloudSyncAvailable` mock 为 true，无孩子时有 `Sync from cloud` 与 `Restore from a backup file` 按钮；点击前者后出现标题 `Cloud sync`，点击后者后出现 `Import and export`。
  - `onboarding hides cloud restore when unavailable`：mock 为 false → 只有 `Restore from a backup file`。
  - `returns to records after a cloud restore`：在 onboarding 的 Cloud 页触发 `onJoined` 后 `setPage("Records")` 被调用（可 mock `CloudSettings` 为调用 `onJoined` 的按钮）。

- [ ] **Step 2: 运行确认失败**

  Run: `pnpm --filter @little-days/app exec vitest run src/features/little-days/App.test.tsx`
  Expected: FAIL

- [ ] **Step 3: 实现**：在 `ChildForm` 与 `ListeningLauncher` 之间加 `<section className="onboarding-restore">`，标题 `Already have data?`，两个 `Button variant="outline"`；onboarding 设置分支中 `<CloudSettings onJoined={() => setPage("Records")} />`。备份导入不改动：导入成功后已有孩子，`Workspace` 渲染 `Focus` 并停留在其「导入与导出」页显示成功信息，用户自行返回。

- [ ] **Step 4: 运行确认通过**：同 Step 2；然后 `pnpm check:ui && pnpm typecheck && pnpm test`，Expected: 全部通过。

- [ ] **Step 5: Commit**

  ```bash
  git add apps/app/src/features/little-days
  git commit -m "feat(onboarding): offer cloud sync and backup restore on first launch"
  ```

### Task 5: 文档

**Files:**
- Modify: `docs/cloud-sync.md`（「Data model and failure behavior」开头段落）

- [ ] **Step 1:** 补充：首次关联先只读预览；三种结果（合并到云端孩子 / 新孩子 / 云端覆盖并保存恢复备份）；被合并的本机孩子 ID 不进入同步状态；未改动的默认类型以云端为准。删去「The user explicitly opts in before local records are uploaded」之外与新流程矛盾的描述。
- [ ] **Step 2: Commit** `git commit -am "docs(cloud-sync): document first-time join choices"`
