# 十万行受控文档

让应用拥有文档。控件显示有限的投影，并提交编辑提议。两个视图共享十万行文本，却各有可见页、光标和输入法状态时，这种划分尤其重要。开启 `ui-editing` 后，`meneau::prelude` 会提供本页使用的编辑类型。

<!-- anchor: protocol -->
## 跟踪提议到确认的全过程

一份存储对应一个 `DocumentKey`。每次挂载分配不同的 `ViewKey`，复用标签时也要换新。订阅模型的 `TextAreaEvent::EditRequested`，保存订阅句柄。将原始的一次性 `EditTicket` 交回发起请求的编辑区。

```text
Document + revision + undo/redo
            |
TextSnapshot + ProjectionSpec
            |
ControlledTextArea::new
            | input / IME commit
PendingEdit { request: EditRequest, ticket: EditTicket }
            |
   validate + apply at owner
         /           \
    accepted        rejected
        |               |
resolve_and_update   resolve(Rejected)
        |
update other views
        |
resync if revisions were coalesced
```

<!-- anchor: projection -->
## 在 CRLF 文档中保持原始偏移

`ProjectionSpec::lines` 是从零开始的半开区间。`TextSnapshot::read_lines` 返回绝对 UTF-8 起始字节和连续原始行，保留内部换行，省略所请求最后一行之后的换行。文件末尾的空行也要计数。选区两端均用原始 UTF-8 绝对字节偏移。

例如 `a` 后接 CRLF 再接 `中`，第二行从字节 3 开始，到字节 6 结束。整个投影规范化后，局部 UTF-16 位置 2 映射到原始字节 3。用 `utf16_to_document` 做转换。拒绝切开字符或 CRLF 的范围，确保选区落在已发布投影中有效的字素边界上。

<!-- anchor: atomic -->
## 原子确认与安装

关闭默认项，只开启 `ui-editing`，试做一个单行文档所有者。这个独立示例接收已知替换，检查实时修订号，发布新快照并验证显示文本。真实应用要按意图分支，并在提交前检查可写性与存活状态。

<!-- example: advanced-atomic; profile: editing -->
```rust
use meneau::prelude::*;
use std::{cell::RefCell, ops::Range, rc::Rc};

struct Line(u64, String);

impl TextSnapshot for Line {
    fn document_key(&self) -> DocumentKey { DocumentKey(1) }
    fn revision(&self) -> u64 { self.0 }
    fn line_count(&self) -> usize { 1 }
    fn read_lines(&self, lines: Range<usize>) -> Option<(usize, String)> {
        (lines == (0..1)).then(|| (0, self.1.clone()))
    }
}

fn main() {
    let mut app = AppContext::new();
    let mut doc = Line(7, "abc".into());
    let spec = ProjectionSpec {
        view: ViewKey(2), lines: 0..1, selection: TextSelection::caret(3),
    };
    let area = ControlledTextArea::new(&doc, spec.clone(), &mut app).unwrap();
    let inbox = Rc::new(RefCell::new(None));
    let sink = inbox.clone();
    let _sub = app.subscribe(area.model(), move |event: &TextAreaEvent, _| {
        if let TextAreaEvent::EditRequested(edit) = event {
            *sink.borrow_mut() = Some(edit.clone());
        }
    }).unwrap();

    area.replace(2..3, "d", &mut app).unwrap();
    app.flush_effects();
    let edit = inbox.borrow_mut().take().unwrap();
    edit.request.validate(doc.document_key(), spec.view, doc.0, &doc.1).unwrap();
    let EditIntent::ReplaceRange { range, text } = edit.request.intent else {
        panic!("expected replacement")
    };
    doc.1.replace_range(range, text.as_str());
    doc.0 += 1;
    area.resolve_and_update(edit.ticket, &doc, spec, &mut app).unwrap();
    assert_eq!(area.model().read(&app).unwrap().text(), "abd");
}
```

投影校验失败时，修复投影并用同一张待处理票据重试发布。不要重复应用补丁。拒绝操作时，将 `EditOutcome::Rejected` 与原因交给 `resolve`。绝不能把过期范围套用到新修订上。

<!-- anchor: conflict -->
## 处理竞争与输入法组字

1. 单独调用 `resolve` 传入 `EditOutcome::Applied` 后，新提议会被阻止，直到 `update` 发布承诺的修订和选区。快照已就绪时优先用 `resolve_and_update`。
2. 换算另一视图的选区并调用 `update`。若所有者合并更新而跳过已确认修订，只有更新的修订才能通过 `resync` 覆盖约定选区。身份和修订单调性检查仍然生效。
3. 输入法 preedit 只作临时显示。空 preedit 后可能紧跟最终 commit。底层修订变化时处理拒绝并刷新投影。最终文本只提交一次，走与键盘编辑相同的校验。

<!-- anchor: large-file -->
## 复现双视图场景

在工作区根目录执行下列命令。[十万行示例](../../../crates/meneau/examples/controlled_document.rs)每次投影 256 行，用逆向补丁维护撤销和重做，分别进行确认与发布。重复或乱序回复的处理见[协议测试](https://github.com/moltapy/Meneau/blob/v0.3.1/crates/meneau-ui/tests/controlled_document.rs)。

```bash
cargo run --locked -p meneau --example controlled_document -- --verify-json
```
