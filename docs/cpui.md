# TunnelDesk CPUI 客户端

CPUI 客户端使用 Rust 和 CPUI 0.4 在 CPU 上绘制界面。它和原有 Tauri 客户端共用 SSH、端口监听、hosts、凭据库、健康检查和配置管理模块。Windows 便携版可直接运行，无需安装 Node.js、WebView2 或 .NET。

## 安装与自动更新

从 [GitHub Releases](https://github.com/NeoZineMind/tunneldesk/releases/latest) 选择与系统架构匹配的 `-setup.exe`。首次安装使用当前用户的 `%LOCALAPPDATA%\TunnelDesk`，升级时会识别已有的 Tauri 或 CPUI 安装目录。安装器会创建开始菜单快捷方式，可以选择创建桌面快捷方式。在 Windows 的“已安装的应用”中卸载会保留个人配置和凭据。

- 使用 Windows Tauri 版的用户可以通过原更新入口升级。手动安装前请先保存并停止环境，再从托盘退出。安装器不会强制结束正在运行的进程。
- CPUI 正式版启动时和每隔 24 小时检查一次。发现更新后，侧栏“应用设置”会显示提示。也可在“软件更新”中手动检查。停止环境并处理草稿后，确认下载，校验成功才会启动安装器并重启。下载可以取消。
- 应用内升级使用安装包，便携版原文件会保留。希望继续使用便携版时，请退出应用并将新版 ZIP 解压到原位置。
- 如需无人值守安装或卸载，向安装包或 `uninstall.exe` 传入 `/S`。不支持静默降级。

## 使用便携版

1. 将符合系统架构的 ZIP 解压到一个固定目录。先从托盘退出已有的 TunnelDesk 实例，否则启动时会唤醒已运行的窗口。
2. 双击 `TunnelDesk.exe`。Windows 发行版沿用项目的管理员权限清单，以便管理 hosts 文件。若之前启用了自动启动环境或自动清理，启动时会沿用这些设置。
3. 首次使用时进入“SSH 隧道”，编辑默认连接，选择密码、私钥文件或 SSH Agent。点击“保存并测试”，通过独立渠道核实指纹后再确认。已保存指纹发生变化时会阻止认证，需要停止环境后用“核对指纹”重新确认。
4. 在“服务映射”中添加服务。例如为 `db.internal:3306` 指定本地端口 `13306`，启动环境后通过 `db.internal:13306` 访问。留空本地端口会沿用远端端口。自动分配仅检查当前可用性，启动时会再次检查。
5. “连接诊断”可以检查占用者、容错启动、重试跳过的服务和清理受管 hosts 区块。“应用设置”可以调整健康检查间隔、启动行为、主题及备份。窗口关闭后是否继续驻留由关闭偏好决定，可从托盘菜单退出。

Windows 数据目录为 `%APPDATA%\TunnelDesk`。两个客户端共用 `settings.json`、`profiles.json`、`known_hosts.json` 和系统凭据库。切换版本前建议先在设置页创建配置备份。导出环境仅包含服务配置，备份不含密码、私钥文件或主机信任记录。不要同时编辑两个版本的配置。

修改服务、隧道、环境、行为设置或恢复备份前请停止当前环境。编辑器保存时校验磁盘版本，拒绝覆盖已发生变化的文件。导入先预览合并结果，缺失的隧道需要映射到本机已有的隧道。登录启动项会指向当前运行的程序，移动便携版后请在新位置重新开启。

## 批量编辑与统一保存

1. 停止环境后，在“服务映射”点击“批量选择”。可以逐行勾选，也可以搜索后点“选中全部结果”。缩小搜索范围时，已隐藏的服务会自动取消勾选。
2. 点击“批量修改”，选择新的 SSH 隧道或勾选“更改分组”。可以输入新组名、选择现有分组，或留空移至未分组。可以同时改两项。点“应用到草稿”后，移入的服务会按原顺序追加到目标组末尾。
3. 退出选择模式后，可拖动行首手柄，在同组目标行的上半部或下半部松开，插入该行之前或之后。按 `Esc` 取消拖动。手柄聚焦时可用上下方向键移动，也可以使用“更多”里的上移和下移。排序时同组中被搜索隐藏的行仍保留在完整列表中。
4. 新增、编辑、复制、删除、启停单个服务、批量修改和排序都会先进入当前环境的草稿。底部点“保存配置”或在列表按 `Ctrl+S`，一次保存全部修改并自动备份一次。点“放弃更改”并确认，可恢复上次保存的配置。

草稿仅保存在内存中，切换侧栏页面会保留。切换环境、刷新配置、启动环境、导入导出或退出前，可以选择保存并继续、丢弃并继续或取消。写入失败时保留草稿，后续操作会暂停。

## 编辑与快捷键

- 在“服务映射”按 `Ctrl+F` 搜索，按 `Ctrl+N` 新增。点击服务名即可编辑。运行时仍可复制连接地址，“更多”菜单提供本地监听、IP 和远端地址。
- 粘贴 `db.internal:3306` 会自动填入远端端口。逐字输入时，在移出输入框、按回车或保存时拆分。已有本地端口会保留。
- 同一环境里，相同域名共用本地 IP。若已有服务占用相同的监听地址，请点“换个端口”。系统进程占用只作提示，保存前不会终止占用进程。“复制为新服务”会自动建议新端口，保存后才写入配置。
- 服务编辑器中按 `Ctrl+S` 将当前表单应用到草稿，按 `Esc` 取消本次编辑。选择“应用并新增”会沿用分组和 SSH 隧道。取消当前编辑不会丢掉已经应用的其他改动。
- 编辑已有隧道会保留默认隧道。“保存并测试”在保存成功后测试刚编辑的隧道。切换密码和私钥时两种输入分别保留在当前表单中，保存时只提交所选方式的凭据。凭据写入失败时，隧道配置可能已保存，表单会保留输入供重试。

## 从源代码构建

在仓库根目录使用 Rust stable、Windows MSVC Build Tools 和 Windows SDK。以下命令已将 Tauri 相关的运行依赖排除在 CPUI 构建之外。调试版使用普通用户权限，实际写入 hosts 需要提升权限。

```powershell
cargo run --manifest-path src-tauri/Cargo.toml --locked
.\scripts\package-cpui.ps1 -Architecture x64
.\scripts\package-cpui.ps1 -Architecture arm64
```

打包使用 PowerShell 7 和 NSIS 3（`makensis.exe` 放入 PATH 或安装到默认目录），输出到 `artifacts/cpui/v<版本>/<架构>/`，包含静态链接 MSVC 运行库的 EXE、ZIP、NSIS 安装包和 SHA256SUMS.txt。ARM64 交叉编译还需要 `aarch64-pc-windows-msvc` Rust 目标、ARM64 MSVC 库、链接器及 Clang。依赖已缓存时可加 `-Offline`。

## 验证

```powershell
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features cpui-ui --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features cpui-ui
cargo test --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features tauri-ui
cargo build --manifest-path src-tauri/Cargo.toml --locked --no-default-features --features cpui-ui --bin tunneldesk-cpui
.\scripts\test-cpui-window.ps1
.\scripts\test-cpui-installer.ps1
# 签名测试需要先运行 pnpm install --frozen-lockfile
.\scripts\test-cpui-update.ps1
```

测试使用临时配置、回环网络和模拟数据。设置 `TUNNELDESK_RENDER_TESTS=1` 再运行 CPUI 测试，可将浅色和深色样例导出到 `src-tauri/target/cpui-snapshots/`。窗口测试会单独启动 Windows 调试版并等待正常关闭，使用独立 APPDATA、禁用的环境和空服务列表。

## 发布验证

GitHub 发布流程检查标签与三个版本文件的一致性。签名步骤使用现有的 Tauri 密钥，给 NSIS 安装包和更新信息分别签名。Windows 旧客户端继续读取 `latest.json`，CPUI 读取 `cpui-windows-x64.json` 或 `cpui-windows-arm64.json`。客户端验证签名、产品、架构、稳定版号、大小与 SHA-256，仅接受比当前版本新的正式版。更新签名独立于 Windows Authenticode 证书签名。

安装测试使用独立的临时目录、注册表项和快捷方式。签名测试生成临时密钥。正式构建使用应用内置公钥再次验签，核对每个平台的产物后才发布。
