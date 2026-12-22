# MN-0010　门面、依赖裁剪与破坏性升级

**状态**　已接受（Accepted）　·　2026-12-20

**归属**　Meneau 门面与发布　·　R7

**历史关系**　取代原 ADR-05 的导出规则与 ADR-07 的退役条件。

**背景**　门面隐藏旧导出并不意味着依赖图中关闭了 testing。旧示例和外部 preview 仍可迫使旧应用模型长期存活。

**决定**　应用只依赖 meneau。窗口、主题、控件、文字与呈现由门面按功能组合。生产路径不引入测试工具和 CPU 参考后端。

**取舍**　底层控件和历史测试仍可按模块路径访问。产品代码不再使用业务层 WindowView 转发。升级依靠配对提交和制品回退。

## 实施边界

0.2.0 的 meneau 默认启用 theme-config、ui-editing、render 和 window。render 转发 gpu，window 包含 render。software 与 ui-testing 均需显式选择。工作区测试通过开发依赖启用编辑、快照和 CPU/GPU 对照。meneau-theme 独立构建时默认启用 config，门面可关闭它。

prelude 中的 Entity、WeakEntity、Popover、Tooltip、SelectOption 都指向 runtime。Application、RenderView 与 UiElement 构成标准入口。删除 Runtime 前缀别名。历史回归示例 pane_shell 和 invalidation 显式引用 ui 内标记 deprecated 的 App、View 和 ViewContext。新应用从 hello、background_updates 和 pane_shell_v2 起步。

**验收**　G02、G36、G38。

## 验收用例

以下为联合验收标准。实测覆盖范围见文末记录。

### G02　同源和依赖边界

R7　·　下游应用联合验收

- **操作**　对三个目标运行 cargo metadata、普通依赖树和源文件语法检查。加入一条页面 cfg 和绕过服务的打开命令作为反例。
- **标准**　三端入口、受管源码摘要与核心 feature 一致。两个反例都被拒绝。编辑器无 GUI，meneau-window 无 UI 和主题依赖，保留渲染器与 wgpu。普通页面无系统分支。
- **留证**　依赖图与反例日志。

### G36　旧路径退役

R7　·　Meneau 门面与发布

- **操作**　检查门面、示例、Shell 与独立 preview，执行默认、无默认、纯软件和测试 feature 组合。
- **标准**　生产无 testing 和 software，最小组合无 window/GPU。两个消费者无旧 WindowView 转发。默认门面与 prelude 无旧 App/View 入口，历史 UI 路径已弃用。迁移示例可编译运行。
- **留证**　普通依赖树、符号清单及构建日志。

### G38　发布及回退演练

R7　·　下游应用联合验收

- **操作**　在隔离数据副本升级、写入新草稿、恢复旧组合，再回到新组合。核对所有用例证据。
- **标准**　旧程序不读写新格式，新增数据可导出并重新导入或保留于新版只读副本。两仓按配对版本回退。无证据项保持未验收。
- **留证**　双向演练与发布清单。

## 复核记录

2026-12-20，Windows x86_64，基于 Meneau 0.2.0 候选工作树及私有下游应用集成环境完成 R7 复核。

- **G02 · 通过**（C2、C5、C11、C12、C18、C19）Windows、macOS、Linux 三目标解析一致。两个页面反例被拒绝。editor 无 Meneau，window 保留 GPU 且无 UI 和主题依赖，两个消费者仅直连门面。
- **G36 · 通过**（C1、C2、C3、C4、C5、C6、C7、C8、C9、C13、C14、C15、C16、C17、C22）默认与最小依赖树、纯软件、测试特性、门面类型断言、旧入口编译失败、示例构建和两消费者 smoke。
- **G38 · 通过**（C11、C12）隔离目录模拟通过。迁移后修改新会话、救援草稿，按旧目录重新打开，确认旧数据与项目原文未变。再升级复用已发布代，按清单导出并重载草稿。未切换历史二进制。

本决策没有独立的跨端实机放行结论。四桌面联合流程见 G03。
