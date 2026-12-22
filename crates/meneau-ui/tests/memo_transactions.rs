use meneau_ui::runtime::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[test]
fn memo_equal_output_updates_dependencies() {
    let mut cx = AppContext::new();
    let flag = cx.signal(false);
    let left = cx.signal(1);
    let right = cx.signal(1);
    let hits = Rc::new(Cell::new(0));
    let memo = {
        let (a, b, f, n) = (left.clone(), right.clone(), flag.clone(), hits.clone());
        cx.memo(move |app| {
            n.set(n.get() + 1);
            if f.get(app).unwrap() {
                b.get(app)
            } else {
                a.get(app)
            }
        })
    };
    flag.set(true, &mut cx);
    left.set(3, &mut cx);
    assert_eq!(hits.get(), 2);
    right.set(4, &mut cx);
    assert_eq!(memo.get(&cx), Some(Some(4)));
}

#[test]
fn diamond_emits_final_value_once() {
    let mut cx = AppContext::new();
    let signal = cx.signal(2);
    let a = signal.clone();
    let b = signal.clone();
    let twice = cx.memo(move |app| a.get(app).unwrap() * 2);
    let plus = cx.memo(move |app| b.get(app).unwrap() + 3);
    let values = Rc::new(RefCell::new(Vec::new()));
    let observed = values.clone();
    let sum = cx.memo(move |app| {
        let v = twice.get(app).unwrap() + plus.get(app).unwrap();
        observed.borrow_mut().push(v);
        v
    });
    signal.set(6, &mut cx);
    assert_eq!(sum.get(&cx), Some(21));
    assert_eq!(values.take(), [9, 21]);
}
#[test]
fn nested_batch_coalesces_sources() {
    let mut cx = AppContext::new();
    let outer = cx.new_entity(|_| ());
    let inner = cx.new_entity(|_| ());
    let a = cx.signal(1);
    let b = cx.signal(2);
    let hits = Rc::new(Cell::new(0));
    let memo = {
        let (a, b, n) = (a.clone(), b.clone(), hits.clone());
        cx.memo(move |app| {
            n.set(n.get() + 1);
            a.get(app).unwrap() + b.get(app).unwrap()
        })
    };
    outer.update(&mut cx, |_, tx| {
        a.set(10, tx.app());
        inner.update(tx.app(), |_, child| {
            b.set(20, child.app());
        });
        a.set(12, tx.app());
    });
    assert_eq!(hits.get(), 2);
    assert_eq!(memo.get(&cx), Some(32));
    outer.update(&mut cx, |_, tx| {
        a.set(22, tx.app());
        assert_eq!(memo.signal().read(tx.app()), Some(&42));
        b.set(18, tx.app());
        assert_eq!(memo.get(tx.app()), Some(40));
    });
    assert_eq!(memo.get(&cx), Some(40));
}

#[test]
fn panic_restores_tracking_stack() {
    let mut cx = AppContext::new();
    let s = cx.signal(0);
    let a = s.clone();
    let memo = cx.memo(move |app| {
        let v = a.get(app).unwrap();
        assert_ne!(v, 1);
        v
    });
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.set(1, &mut cx);
    }));
    assert!(failed.is_err());
    s.set(2, &mut cx);
    assert_eq!(memo.get(&cx), Some(2));
}

#[test]
fn dependency_cycle_does_not_recurse() {
    let mut cx = AppContext::new();
    let s = cx.signal(0);
    let a = s.clone();
    let holder = Rc::new(RefCell::new(None::<Memo<i32>>));
    let captured = holder.clone();
    let memo = cx.memo(move |app| {
        a.get(app).unwrap()
            + captured
                .borrow()
                .as_ref()
                .and_then(|value| value.get(app))
                .unwrap_or(0)
    });
    *holder.borrow_mut() = Some(memo.clone());
    s.set(2, &mut cx);
    s.set(3, &mut cx);
    assert!(memo.get(&cx).is_some());
    holder.take();
}
