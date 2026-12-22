# MN-0014　门面与显式导出

**状态**　已接受（Accepted）　·　2026-12-22　·　[0.3.0 M1](../spec/0.3.0-spec.md)

**背景**　[MN-0010](0010-distribution.md) 的门面曾通过通配符引入同名类型，外部使用者可能解析到旧控件。

**决定**　根层与 prelude 显式选择 runtime 的 Task、ScrollView、Dock、Markdown、Menu、RichText、Select、Splitter、TabBar、TextArea、TextField、Entity。编辑控件仅随 ui-editing 导出。Application 依赖 window。旧协议保留限定路径，旧 App、Executor、TestApp 不进入推荐导入集合。

**迁移义务**　M1 的 runtime::Task 仍为非泛型。M3 切换作用域 Task<T> 时须同步更新根层、prelude、白名单、五组外部消费者、示例及迁移指南，退役重复控件与旧宿主。

**验证**　prelude_guard 检查导出清单和通配符。独立消费者在默认、无默认、software、ui-editing 和组合配置核对类型身份及负向编译诊断。M0 断言可由 `0b72f27:crates/meneau/tests/prelude_baseline.rs` 复核。
