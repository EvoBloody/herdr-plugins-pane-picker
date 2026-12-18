# Pane Picker

Herdr 的独立 Rust 选择器：完整显示 **workspace → tab → pane**，以只读终端预览区分重名 pane。界面使用英文，原有名称和终端内容不翻译。

## 设计目标

- 在完整的 workspace → tab → pane 树中定位终端目标，保留层级上下文。
- 通过只读终端预览区分重名 pane，无需反复切换终端查看内容。
- 结合文字搜索、方向键导航和无前缀冲突的 Ctrl 快捷码，减少大量 pane 下的定位操作。

## 安装与入口

运行平台为 macOS / Linux，不支持 Windows；要求 Herdr 0.9.5+。运行 release 二进制不需要 Python，Python 3 仅用于测试。

平台验证范围为 macOS ARM64；Linux 尚未经过实机验证。

### 从 GitHub 安装（推荐）

本仓库为 SHA-256 对象格式。Herdr 0.9.5 的安装器以默认 SHA-1 初始化临时仓库，安装和更新时需要为 Git 指定对象格式：

```sh
GIT_DEFAULT_HASH=sha256 herdr plugin install EvoBloody/herdr-plugins-pane-picker --ref master
GIT_DEFAULT_HASH=sha256 herdr plugin update evo.pane-picker
```

安装按插件清单执行 `cargo build --release --locked` 并清理编译中间产物（安装体积仅数 MB；更新需重新编译），需要 Rust / Cargo 1.100+。不指定 `--ref` 时按远端 HEAD（默认分支）安装。

也可全局设置 `git config --global init.defaultObjectFormat sha256` 代替每条命令的前缀；这会使之后所有新建仓库默认 SHA-256，向仍是 SHA-1 的旧仓库推送时会再次出现格式不匹配，按需取舍。

### 源码构建 + 本地 link（开发者）

较新的 Git（实测 2.54）执行 `git clone` 时会自动匹配远端对象格式。克隆后切换到仓库根目录（包含 `Cargo.toml` 和 `herdr-plugin.toml`），在 Herdr 管理的终端内执行：

```sh
cargo build --release --locked
herdr plugin link "$PWD" --enabled
herdr plugin action list --plugin evo.pane-picker
herdr plugin action invoke evo.pane-picker.open
```

ID 为 `evo.pane-picker`，action 为 `open`，pane entrypoint 为 `picker`。默认 popup 宽为屏幕 50%、高 80%；内部保持左树 60%、右预览 40%，快捷码固定在每行右侧，并与右边框留一格空白。以 link 方式安装时，修改 Rust 源码后需要重新构建。

如需使用 Ctrl+G 打开插件，在 Herdr 主配置中添加以下动作；若已有同键绑定，请先调整，勿重复定义：

```toml
[[keys.command]]
key = "ctrl+g"
type = "plugin_action"
command = "evo.pane-picker.open"
description = "Open Pane Picker"
```

如需将原生 Go to 绑定到 `prefix+g`，在主配置**现有的 `[keys]` 段内**设置 `goto = "prefix+g"`；prefix 使用 Herdr 主配置中定义的值。

快捷键由 Herdr 主配置管理，插件不会自动添加绑定。修改主配置后，用 `herdr config check` 校验，通过后再执行 `herdr server reload-config`。

## 配置

用 `herdr plugin config-dir evo.pane-picker` 查询。默认文件：

`~/.config/herdr/plugins/config/evo.pane-picker/config.toml`

第一次打开只在文件不存在时创建默认配置，不覆盖已有文件；错误配置明确报错。修改后重新打开生效，面板没有运行时模式开关。

```toml
# panes：父级仅分组，只有 pane 可选
# all：workspace/tab/pane 都可选、都分配快捷码
selectable_nodes = "panes"

# true：保留浏览状态下 a/b/d/i/w 过滤
status_filters = false

# 弹窗占屏幕宽度的百分比，整数 1..100
popup_width_percent = 50

# 预览占弹窗宽度的百分比，整数 1..99；树列表使用剩余宽度
preview_width_percent = 40

# pane 信息占预览栏高度的百分比，整数 1..99；下方分割线隔开终端预览
preview_info_percent = 15
```

三个布局参数均在重新打开插件时生效，无需重载 Herdr 主配置。旧配置缺少布局字段时使用默认值 50/40/15；范围或类型错误会明确报错，不静默修正。

all 模式的父节点预览其当前活动 pane，并明确标注 `Active pane`；确认后调用对应 workspace/tab 的 focus API。

## 面板操作

| 输入 | 行为 |
|---|---|
| ↑ / ↓ | 在可选且匹配的目标间移动，不环绕 |
| ← / → | 切换到前后有匹配目标的 workspace，不移动搜索光标 |
| PageUp / PageDown | 按 10 个可选目标移动 |
| 普通文字 / 粘贴 | 在搜索末尾追加；Backspace 删除末尾字符 |
| Enter | 跳转当前合法目标；无结果不跳转 |
| Esc | 先取消待续快捷码；否则先清查询、退出搜索模式或关闭 |
| Ctrl+G / Ctrl+C | 直接关闭 |
| 鼠标在左侧树内移动 | 悬停选中条目，预览跟随切换 |
| 左键点击左侧树内条目 | 立即跳转该目标 |
| 左侧树内滚轮 | 上下移动选中目标 |
| 点击其他 pane / 切换焦点 | 关闭面板（失焦自动关闭） |
| Shift+← / → | 水平滚动 TUI 或未知内容的预览，不切换 workspace |
| Shift+↑ / ↓ | 上下滚动预览，不切换选中目标 |
| 鼠标位于右侧预览栏时滚轮 | 纵向滚动预览；Shift+滚轮或横向滚轮可水平滚动 |
| 显示码 `^ds` | 一直按住 Ctrl，依次按 D、S，完整码后直接跳转 |

快捷码随机分配、无前缀冲突，目标多时使用多字母码。同次打开已有目标的码不变，搜索不洗牌，删除目标的码不挪给其他目标；无效码不跳转。

Ctrl+S 可作为随机快捷码的一部分；raw mode 禁用软件流控。C/G 保留取消，H/I/J/M 与 Backspace/Tab/LF/CR 的终端别名冲突，Z 保留，因此不参与分配。

开启状态过滤时，a=All、b=Blocked、d=Done、i=Idle、w=Working；这五个字母从快捷码所有位置移除。按 `/` 进入搜索后，它们均作为文字；其他普通字符也能开始搜索。关闭过滤后，普通字母直接用于搜索，兼容的 Ctrl 字母回到候选池（I 仍因 Tab 冲突排除）。过滤和文字搜索互斥。

## 搜索、预览与限制

- workspace/tab 保留为树形分组；pane 行不重复显示 tab 名，也不显示 tab/pane ID。名称保留原生的手动名称、agent 名称/标题和终端序号优先级，普通终端不以原始 shell 的完整用户名/路径作为名称。ID、完整路径与原始标题仍可搜索，也保留在右侧概览中。
- 行内使用固定列：名称｜类型｜状态｜快捷码。普通终端按原生显示 `terminal / shell`；agent 显示类型（如 claude）和状态（如 idle/working）。列边界对所有行一致，长名称安全裁切；极窄时优先保留名称和快捷码，隐藏两列元数据以免重叠。
- 右侧概览中的 `branch:` 单独占一行，不与状态或 agent 类型混排。
- 右侧预览栏上方为 pane 信息，默认占该栏内部高度 15%，下方有水平分割线，再显示终端预览。可调 `preview_info_percent`；受字符格取整和分割线/页脚空间约束，信息较多时可调高比例。
- 搜索忽略大小写、按空白分词，同一字段中包含所有词才匹配，不做 fuzzy 排名。
- 字段包括 workspace/tab/pane 名称与标题、agent 类型/显示名、分支、cwd/foreground cwd、pane ID；父级名称可命中后代 pane。**不搜索终端正文。** 完整树保留，非匹配项变暗，可见命中文字高亮。
- `pane.read` 使用 visible + ANSI；切换立即请求，停留约 500ms 刷新，元数据约 1.5 秒刷新。预览不会发送输入、调整目标尺寸或改变焦点。
- 支持文本和常见 SGR 颜色样式，不是图片截图，也不是完整终端模拟器；不直通 OSC、DCS、剪贴板、超链接或光标控制序列。
- 预览自动识别显示方式：常见流式命令、普通 shell 输出及明确日志采用自动换行；已知 TUI、agent、带布局边框的内容和无法识别的情况保留原始列布局并水平滚动。识别结合只读 `pane.process_info` 的前台进程名称、agent 元数据及内容特征，不是绝对准确的类型识别；证据不足时保守使用 scroll，显示模式无需单独配置。
- 预览页脚显示 `wrap` 或 `scroll`。换行按实际显示行数计算底部视图，保留 ANSI 颜色和 Unicode 字符；超出高度后可纵向滚动。更换目标时滚动位置重置，同一目标刷新时保留并按边界裁切。普通方向键仍用于左侧导航。
- 前台进程证据约缓存 1.5 秒；此可选 API 失败不会丢弃终端内容，只会退回保守判断。不会执行目标命令、发输入或改变源 pane 尺寸。
- 按配置比例保持左右布局（默认 60%/40%），极小尺寸提示扩大终端。旧选择的预览结果不会覆盖新目标。
- API 约 1 秒超时，响应上限 8 MiB；失败显示概览与英文错误。pane focus 失败不回退到别的 tab/pane。
- 仅连接当前 socket 会话，不跨独立会话或 SSH。使用 Herdr 0.9.5 的 focus API 跳转时，同一会话的其他 client 可能同步切换目标 tab。
- 不上传终端内容，不转发调用上下文中的所选正文；必要的 Git 分支回退只读本地元数据，不运行项目代码。

## 架构

| 模块 | 职责 |
|---|---|
| `main.rs` | 解析 `open` / `run` 入口，读取配置并打开 popup 或启动界面 |
| `config.rs` | 加载配置、创建默认模板并校验字段 |
| `client.rs` | 通过 Unix socket 与 Herdr API 通信，限制请求时间和响应大小，并维护失焦事件订阅 |
| `model.rs` | 将会话快照转换为三级树，整理名称、概览和搜索字段 |
| `state.rs` | 管理选择、导航、搜索、状态过滤和快捷码输入 |
| `hints.rs` | 分配稳定、随机且无前缀冲突的 Ctrl 快捷码 |
| `preview.rs` | 解析安全的 ANSI 样式、识别显示模式并维护预览滚动状态 |
| `runtime.rs` | 调度后台快照、预览和跳转任务，处理终端输入与生命周期 |
| `ui.rs` | 使用 Ratatui 渲染树列表、概览和终端预览 |

会话快照生成 `Inventory`，由 `State` 管理交互状态，再交给界面渲染。选中目标后，后台读取前台进程信息和可见终端内容，经过 ANSI 样式解析及显示模式识别，更新 `PreviewView`。

元数据与预览/跳转由两个后台线程处理，另有独立线程订阅 Herdr 焦点事件实现失焦关闭；预览队列仅保留最新待处理任务，并使用目标代次标识拒绝过时结果。浏览和预览只读，确认目标时才调用对应的 focus API。

## 开发与测试

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
python3 -I tests/pty.py target/release/herdr-pane-picker
herdr plugin log list --plugin evo.pane-picker
```

测试覆盖配置/模型、树与搜索、过滤/状态机、前缀码、真实 Unix socket、ANSI 安全、代次保护、后台队列及 CLI/manifest。PTY 测试仅使用独立伪终端和本地测试 API，覆盖多字母 Ctrl、Ctrl+S/raw/终端恢复、focus 失败不回退、缩放、自动换行、未知/TUI 水平滚动、鼠标滚动隔离、悬停选中与点击跳转、失焦关闭及 agent 模式优先级，不操作用户真实 pane。

## 已知限制

- 预览尾部的空白行（包括纯彩色空格行）会被尾部视图裁掉。
- `all` 模式选中 workspace 时，概览未显示活动 tab 名称；活动 pane 的来源 ID 和跳转目标不受影响。
