RicoArena {{version}}（{{target}}）

规则确定、可复现的坦克 AI 竞技场：真人和 bot 对战，脚本 bot 与强化学习策略同台比赛，
每一局都能回放并逐位重算校验。

启动
----
Windows：双击 rico-arena.exe。
Linux：在这个文件夹里运行 ./rico-arena 。

程序启动后会自动用默认浏览器打开 http://127.0.0.1:8770/ 。没有自动打开时，手动在浏览器里
输入这个地址。关闭程序窗口（或按 Ctrl+C）即停止服务。再次双击时，如果服务已经在运行，
只会重新打开页面。

不需要安装任何其他软件。卸载：删掉这个文件夹即可。

四个功能区
----------
对战：键盘（W/S 前后、A/D 转向、空格开火；2P 用方向键和回车）或手柄，对内置 bot、训练策略
      或上传的 bot；也可以本地双人。每一回合自动存为回放。
回放：时间轴拖动、弹道和击毁标注、bot 调试叠加；浏览器内重算，核对每个周期哈希。
联赛：管理 bot、开赛季、看天梯和对阵矩阵，每一局都能打开回放。
训练：查看强化学习训练的实时曲线和检查点（需要训练目录，见下文）。

页面右上角的“主题”下拉框或 T 键切换三套视觉主题。

自带的 bot
----------
builtin       内置脚本 bot
duel-m6       强化学习策略（懂武器）
duel-m3       强化学习策略（基础规则时代训练）
rust-basic    Rust 写的基线 bot（WebAssembly）
cpp-basic     C++ 写的基线 bot（WebAssembly）
ts-basic      TypeScript 基线 bot：需要本机装 Node.js 22.18 以上
py-basic      Python 基线 bot：需要本机装 Python 3.8 以上

缺少 Node.js 或 Python 时，对应的 bot 在页面上标为“本机不可用”，其余功能照常。
上传的 Python bot 不在沙箱里运行，只上传你信任的代码。

数据
----
赛季、回放和上传的 bot 存在这个文件夹的 data 子目录里。文件夹不可写时改存到
Windows 的 %LOCALAPPDATA%\RicoArena 或 Linux 的 ~/.local/share/rico-arena 。

命令行参数
----------
rico-arena [--port 8770] [--bind 127.0.0.1] [--data 目录] [--runs 训练目录]... [--no-browser]
  --port        端口，默认 8770
  --runs        强化学习训练目录（每个子目录里有 log.jsonl），可以给多个
  --no-browser  启动时不打开浏览器
  --version     打印版本、内核版本和规则哈希

服务只接受本机的访问。

写自己的 bot：见 docs/ai/bots.md ；规则：见 docs/rulebook/rulebook-v2.md 。

版本 {{version}}，提交 {{commit}}，内核 {{kernel}}，规则哈希 {{rules}}，协议 {{api}}。
第三方软件的许可证见 THIRD_PARTY_LICENSES.txt 。
