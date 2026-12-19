# npm 发布与新包首发操作指南

> 文档类型: 仓库级维护者实操手册 (Release Runbook)
> 适用对象: 本仓维护者与 AI Agent
> 机制背景与设计依据见 [开发指南](development.md)「发布」章、[包分类与发布协议](designs/package-classification.md) 与 [ADR 0009](adrs/0009-npm-distribution-form.md)。

---

## 1. 两条发布路径总览

本仓使用 `.github/workflows/release.yml` + `@lidofinance/multi-semantic-release` + npm **OIDC Trusted Publishing** 免密钥自动发布 (不长期存放 `NPM_TOKEN`), 在每次发布前先复用 `.github/workflows/ci.yml` 的全套三路门禁 (`verify` Linux / `verify-windows` Windows / `verify-macos` macOS), 通过后需人工在 GitHub Actions `environment: release` 批准才会触发发版。

按包是否已经在 npm 上存在过, 分两条路径:

- **路径 A (日常迭代发布)**: 包已发过至少一版 (如已发过 `1.0.0` 且 Trusted Publisher 已对齐 `iyowei/clis`), 只需按 Conventional Commits 提交并推送 `main`, 批准 GitHub Actions 即可。
- **路径 B (新包或双包首次公开发布)**: 包从未发上 npm (`npm view <pkg>` 返回 `E404`)。由于 npm 不允许对尚不存在的包预登记 Trusted Publisher, 且 `semantic-release` 首次发布固定取 `1.0.0`, 必须先手工发一次 `0.0.1-stage` 起步版 + 登记 Trusted Publisher, 再交由自动链发出正式 `1.0.0`。

> **重要**: `@iyowei/cli-updater` 这类标有 `"private": true` 与 `"clisRole": "shared-lib"` 的仓内私有共享库永远不走本指南, 不得移除 `"private": true`。

---

## 2. 前置条件与环境检查

开始发布前确认以下条件:

1. **双运行时就绪**: 本机已安装 `bun` (版本与根 `package.json` 的 `packageManager` 一致) 与 `node >= 22.18.0`。
2. **本地全绿**: 仓库工作树改动通过 `bun run ci` (覆盖 `scripts/ci.ts` `VERIFY_GROUP` 全部 15 道门禁: `build`、`typecheck`、`test`、`smoke:install`、`lint`、`format-check`、`lint:refs`、`lint:examples`、`lint:deps`、`lint:cli`、`lint:tools`、`lint:c`、`lint:backups`、`lint:platform`、`lint:lockfile`)。
3. **npm 账号权限 (路径 B 或修复 OIDC 时需要)**: 具备 `@iyowei` scope 发布权限与交互式浏览器 2FA / Passkey 验证环境。
4. **GitHub 审批权限**: 具备 `iyowei/clis` 仓库 `environment: release` 的部署审批权限。

---

## 3. 路径 A: 日常版本迭代发布

适用于已经在 npm 上完成首发的非 `private` 包 (例如 `@iyowei/codd` / `@iyowei/codd-cli`、`@iyowei/redd` / `@iyowei/redd-cli`、`@iyowei/sweep` / `@iyowei/sweep-cli`、`@iyowei/fan` / `@iyowei/fan-cli`、`@iyowei/wake` / `@iyowei/wake-cli`、`@iyowei/rim` / `@iyowei/rim-cli` 与 `create-clis`):

1. **按 Conventional Commits 编写提交**:
   - `fix(...)`: 触发 patch 升级 (`1.0.0 -> 1.0.1`)
   - `feat(...)`: 触发 minor 升级 (`1.0.0 -> 1.1.0`)
   - `feat!:` 或正文含 `BREAKING CHANGE:`: 触发 major 升级 (`1.0.0 -> 2.0.0`)
   - `chore:` / `docs:` / `test:` / `refactor:`: 不触发版本号递增
2. **本地预演检查 (push 前必过)**:
   ```shell
   bun run format
   bun run ci
   ```
   涉及发布面 (`package.json` / `verify-release.ts` / `assets` / 新包等) 变更时, 在干净提交后补跑本地发布预检, 提前拦截 `npm pack` 白名单漂移与 `bun.lock` 失配:
   ```shell
   bun run preflight:release
   ```
3. **推送至 `main`**:
   ```shell
   git push origin main
   ```
   (本仓 `lefthook.yml` 会在 `pre-push` 自动再跑一遍 `bun scripts/ci.ts`。)
4. **GitHub Actions 批准**:
   - 打开仓库 GitHub **Actions** -> 找到本次推送对应的 `CI & Release` run;
   - 等待 `checks` (`verify` / `verify-windows` / `verify-macos`) 全部通过;
   - 进入 `release` job -> 点击 **Review deployments** -> 勾选 `release` -> **Approve and deploy**;
   - 批准后自动完成: `npm-trust` OIDC 预检 -> `prepublishOnly` (`build && verify:release`) -> npm 发布 (带 provenance 签名) -> 打 `<pkg>@<version>` git tag -> 建 GitHub Release -> 回写 `CHANGELOG.md`。

---

## 4. 路径 B: 新包 (或双包) 首次公开发布

以双包产品 `@iyowei/<name>` + `@iyowei/<name>-cli` 为例 (单包 CLI 同理, 只需操作单个包)。

### 4.1 解除仓内待首发隔离并同步文档

1. 编辑两个包的 `package.json`:
   - 移除 `"private": true`;
   - 确认 `"version"` (`new:tool` 模板初始为 `"0.1.0"`, 手工起步发 `0.0.1-stage` 后由自动链正式首发 `1.0.0`) 与:
     ```json
     "publishConfig": {
       "access": "public",
       "registry": "https://registry.npmjs.org/"
     }
     ```
2. 补齐两个包的 `README.md` / `README.zh-CN.md`:
   - 添加 `npm version` 与 `npm downloads` 徽章;
   - 去掉待首发 `private: true` 声明, 补全 `npm install` / `bun add` / `bunx` / `npx` 安装命令;
   - 严禁出现逃出包目录的相对链接 (`../`), 引用仓内深层文档一律使用 `https://github.com/iyowei/clis/blob/main/...` 绝对 URL (`lint:refs` 会拦截)。
3. 同步仓级清单文档:
   - [README.md](../README.md) / [README.zh-CN.md](../README.zh-CN.md)
   - [CONTRIBUTING.md](../CONTRIBUTING.md) / [CONTRIBUTING.zh-CN.md](../CONTRIBUTING.zh-CN.md)
   - [SECURITY.md](../SECURITY.md)
   - [docs/README.md](README.md)

### 4.2 本地验证并将目标改动干净提交到 `main`

确认格式、门禁与打包白名单全部通过, 再提交到本地 `main` (先不要 `git push`):

```shell
bun run format
bun run ci
git status --short
git add .
git commit -m "feat(<name>): prepare public npm release"
```

### 4.3 交互登录 npm

```shell
npm adduser --registry=https://registry.npmjs.org/
npm whoami --registry=https://registry.npmjs.org/
```

> 说明: npm CLI 默认官方源域名就是 `https://registry.npmjs.org/` (`www.npmjs.com` 是网页站点域名)。各包 `publishConfig.registry` 与 [npm-trust-guard.ts](../scripts/npm-trust-guard.ts) 的 OIDC audience 均绑定 `registry.npmjs.org`, 请直接按该地址登录。

### 4.4 通过临时干净 Worktree 发布 `0.0.1-stage` 起步版

为什么必须这样做:

- `semantic-release` 首次发布固定发布 `1.0.0` (不支持自定义起始版本)。如果人工先发 `1.0.0` 且不打 tag, 自动链会因 npm 拒绝覆盖已发布的 `1.0.0` 而失败; 如果先发 `0.0.1-stage` 到 `stage` dist-tag, 既让包名在 npm 上建档成功, 又不会占用 `1.0.0`! (注意: npm 异步首发审核管道会在后台自动占用 `0.0.0-stage` 作为内部占位版本, 手工提交 `0.0.0-stage` 会被 `E403 You cannot publish using the version: 0.0.0-stage` 拒绝, 故起步版须用 `0.0.1-stage`; 首次发布返回 `202 Accepted` 后约需 1~3 分钟异步审核完成才可登记 Trusted Publisher。)
- 各包的 `prepublishOnly` 会执行 `verify:release`, 严格要求当前 git 工作树彻底干净且 `dist/manifest.json` 与当前 `HEAD` 一致。直接在 `main` 临时改版本号会导致工作树变脏被拒发, 改用临时分离 `worktree` 最稳妥:

```shell
# 1. 基于当前干净的 main HEAD 创建临时 worktree
git worktree add --detach /tmp/clis-stage HEAD
cd /tmp/clis-stage
bun install --frozen-lockfile

# 2. 仅在该临时 worktree 中把待首发包的 version 改为 0.0.1-stage 并做本地临时提交
#    以 <pkg1> 与 <pkg2> 替换为实际包目录, 例如 packages/fan 与 packages/fan-cli
node -e '
const fs = require("node:fs");
for (const p of ["packages/<api-pkg>/package.json", "packages/<cli-pkg>/package.json"]) {
  const pkg = JSON.parse(fs.readFileSync(p, "utf8"));
  pkg.version = "0.0.1-stage";
  fs.writeFileSync(p, JSON.stringify(pkg, null, 2) + "\n");
}
'
git commit -am "chore: temp 0.0.1-stage bootstrap"

# 3. 依次发布起步版 (触发各自 prepublishOnly 全套验证), 不打任何 git tag
(cd packages/<api-pkg> && npm publish --tag stage --access public --registry=https://registry.npmjs.org/)
(cd packages/<cli-pkg> && npm publish --tag stage --access public --registry=https://registry.npmjs.org/)

# 4. 删除临时 worktree, 回到干净的 main
cd <repo-root>
git worktree remove --force /tmp/clis-stage
```

> 切勿在 git 仓库为 `0.0.1-stage` 创建或推送任何 git tag (`docs/development.md` §发布 已验证补 tag 交接会干扰版本计算)。

### 4.5 登记 npm Trusted Publisher (OIDC)

包在 npm 存在之后, 立即为每个新包绑定 GitHub Actions Trusted Publisher (按提示回车并在浏览器完成一次性验证):

```shell
npm trust github @iyowei/<api-pkg> \
  --file release.yml \
  --repo iyowei/clis \
  --env release \
  --allow-publish \
  --registry=https://registry.npmjs.org/

npm trust github @iyowei/<cli-pkg> \
  --file release.yml \
  --repo iyowei/clis \
  --env release \
  --allow-publish \
  --registry=https://registry.npmjs.org/
```

全部登记完成后, 用仓内对账脚本核对仓内所有非 `private` 包是否均已对齐:

```shell
bun scripts/npm-trust-guard.ts check
```

### 4.6 推送 `main` 并批准 `release` 完成 `1.0.0` 正式首发

```shell
git push origin main
```

推送后到 GitHub Actions `CI & Release` 观察:

1. `checks` 三个前置 job (`verify` / `verify-windows` / `verify-macos`) 全绿;
2. 在 `release` job 处点击 **Review deployments -> Approve and deploy**;
3. 等待 `npm-trust` 与 `Release (multi-semantic-release, OIDC)` 完成;
4. 验证正式版本已切换为 `1.0.0`:

```shell
npm view @iyowei/<api-pkg> version dist-tags --registry=https://registry.npmjs.org/
npm view @iyowei/<cli-pkg> version dist-tags --registry=https://registry.npmjs.org/
```

---

## 5. 常见故障与排查

| 现象 / 报错                                       | 真因                                                                                         | 处置方式                                                                                                                                                    |
| ------------------------------------------------- | -------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `npm trust github` 报 404                         | 目标包名还从未在 npm 发布过或刚发完仍在异步审核中                                            | 先按 `4.4` 发一版 `0.0.1-stage` 并等 1~3 分钟异步审核完成后再执行 `npm trust github`                                                                        |
| `npm publish` 报 `E403 ... version: 0.0.0-stage`  | npm 异步首发审核管道将 `0.0.0-stage` 保留为内部占位版本                                      | 改用 `0.0.1-stage` 发布到 `--tag stage` (见 `4.4`)                                                                                                          |
| `verify:release` 拒发: `工作树不干净` / 摘要不符  | 工作区有未提交改动或 `dist/manifest.json` 指向旧 commit                                      | 保证发布前所有改动已提交, 或使用 `4.4` 临时干净 `worktree` 方案                                                                                             |
| `npm adduser` 后 `npm publish` 仍报 `ENEEDAUTH`   | 登录时的 `--registry` 与包 `publishConfig.registry` 域名不一致 (`.com`/`.org`)               | 统一使用 `--registry=https://registry.npmjs.org/` 登录并确认 `~/.npmrc` 存在对应条目                                                                        |
| `release` job 报 `npm-trust` 失败或 `ENONPMTOKEN` | 仓库改名、workflow 文件名或 `environment` 与 npm 侧登记不一致, 或漏配包登记                  | 在本机跑 `bun scripts/npm-trust-guard.ts check` 查看差异, 或按提示跑 `bun scripts/npm-trust-guard.ts fix` 修复                                              |
| 推送 `main` 后 `release` job 被跳过未进审批       | `.github/workflows/release.yml` 的 `checks` (`verify-windows` 等) 未全绿                     | 点进失败的 `checks` job 查看具体报错 (即使是其它 workspace 包的兼容用例挂红也会阻塞整条发布链)                                                              |
| `npm pack` 打包多出 `README*.bak` 或备份文件      | npm 会强制打包包根目录的 `README*` / `LICENSE*` 文件                                         | 备份一律放在仓库外 `~/tmp/repo_backups/`, 切勿留在 `packages/*/` 下 (`verify:release` 发行白名单会拦截多出文件; `lint:backups` 另扫 `.modified`/`.deleted`) |
| `prepare` 阶段 `npm version` 报 `ETARGET`         | npm v11 默认 `workspaces-update=true` 在子包升版后触发 Arborist reify 拉取兄弟包精确钉死版本 | 保持根 `.npmrc` 的 `workspaces-update=false` 与 `release.yml` 的 `npm_config_workspaces_update: 'false'` (`lint-lockfile.test.ts` 已常驻守护)               |

---

## 6. Homebrew Tap (`iyowei/homebrew-tap`) 初始化与自动同步

本仓采用「轻量 npm tarball + `depends_on "bun"`」分发模式 (零依赖 CLI 直接复用 npm `.tgz`; 对在 `tools.manifest.json` 显式声明 `bundleMode: "offline-bundle"` 的纯 JS 依赖 CLI 如 `rim`, 保持 npm `.tgz` 轻盈不变, 同时由流水线装配并审计零原生二进制的离线依赖压缩包 `<formula>-homebrew-<version>.tar.gz` 挂载至对应 GitHub Release, 确保 Homebrew 沙箱内同样全离线安装), 通过 [homebrew-formula.ts](../scripts/homebrew-formula.ts) 与 [.github/workflows/homebrew-tap.yml](../.github/workflows/homebrew-tap.yml) 维持与 npm 发版的单向同步 (管线设计见 [Homebrew Tap 分发管线](designs/homebrew-tap-pipeline.md)):

1. **查看当前符合资格的 CLI 包** (自动筛选已公开发布且零运行期依赖或显式声明 `offline-bundle` 的 CLI, 如 `fan` / `sweep` / `codd` / `redd` / `wake` / `rim`):
   ```shell
   bun scripts/homebrew-formula.ts list
   ```
2. **本地生成 Formula 与离线捆绑包并校核语法** (加 `--from-local` 可零网络离线预览 Formula; `bundle` 子命令可在本地装配并审计 `rim` 的离线纯 JS 压缩包):
   ```shell
   bun scripts/homebrew-formula.ts generate --out-dir /tmp/homebrew-tap-preview --with-readme --verify-ruby
   bun scripts/homebrew-formula.ts bundle --tool rim --from-local --offline-workspace-deps --out-dir /tmp/homebrew-bundle-preview
   ```
3. **一次性初始化远端 Tap 仓库与自动同步**:
   - 在 GitHub 创建公开仓库 `iyowei/homebrew-tap` (默认分支 `main`);
   - 生成仅对 `iyowei/homebrew-tap` 有 `Contents: Read and write` 权限的 Fine-grained PAT, 写入本仓 `iyowei/clis` 的 Actions Secret `HOMEBREW_TAP_TOKEN`;
   - 手动在 GitHub Actions 触发 `Sync Homebrew Tap` (`workflow_dispatch`, 工作流内置 `permissions: contents: write` 与 `GITHUB_TOKEN` 用于挂载 `offline-bundle` 的 Release 资产), 或在本机执行:
     ```shell
     GITHUB_TOKEN=<gh-token> HOMEBREW_TAP_TOKEN=<tap-token> bun scripts/homebrew-formula.ts sync --tap-repo iyowei/homebrew-tap --verify-ruby
     ```
   - 配置完成后, 每次 `CI & Release` 发版成功时 `.github/workflows/homebrew-tap.yml` 会显式检出最新 `main` 并自动同步最新 Formula 至 `iyowei/homebrew-tap` (内置 npm 新版可见性屏障: 以工作区 `package.json` 版本为下限, `/latest` 命中旧 CDN 缓存时直查精确版本 URL 并锁定已就绪元数据, 元数据刚可见时短暂缓冲 `5s` 避开 tarball 复制竞态, `.tgz` 重试附加 `_cb` 缓存穿透参数绕过边缘 404 负缓存并以固定间隔轮询重试至最长 `420s`; 对 `offline-bundle` 包先查对应 GitHub Release 是否已挂载完整资产, 已有则幂等下载验真复用、缺失则现场装配纯 JS 捆绑包并上传; 无版本变化零提交; 未配 `HOMEBREW_TAP_TOKEN` 时自动跳过不阻断 CI)。
4. **终端用户自更新协同**:
   - 经 Homebrew 安装的 CLI 在运行 `<cli> update` 时, 内联的 `@iyowei/cli-updater` 会自动识别 Cellar 路径并读取 `INSTALL_RECEIPT.json` 内的 `source.tap`, 执行 `brew upgrade <tap>/<formula>` (强制重装为 `brew reinstall`) 并在升级后经 `opt/<formula>/libexec/package.json` 核验生效版本。
