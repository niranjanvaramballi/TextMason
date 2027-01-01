use super::super::testkit::setup;
use super::*;
use crate::state::SideView;
use gpui::{Modifiers, TestAppContext};

#[gpui::test]
fn a_long_value_leaves_the_arrow_in_its_row(cx: &mut TestAppContext) {
    let (wb, cx, _) = setup(cx, "native-debug-long-value");
    wb.update(cx, |w, cx| {
        let d = &mut w.state.debug;
        d.set_scopes(&json!({"scopes": [{"name": "Locals", "variablesReference": 1}]}));
        d.set_children(1, &json!({"variables": [{"name": "item", "value": "Item(name='Blue cup', stock=8) ".repeat(20), "variablesReference": 2}, {"name": "low", "value": "[]", "variablesReference": 3}]}));
        d.set_children(2, &json!({"variables": [{"name": "stock", "value": "8"}]}));
        w.show_side_view(SideView::Debug, cx);
    });
    cx.run_until_parked();
    let (long, short) = (cx.debug_bounds("debug-var-arrow-1").unwrap(), cx.debug_bounds("debug-var-arrow-2").unwrap());
    assert_eq!((long.left(), long.size.width), (short.left(), px(12.)));
    cx.simulate_click(long.center(), Modifiers::default());
    wb.read_with(cx, |w, _| assert_eq!(w.state.debug.variable_rows()[2].name, "stock", "a click on the arrow opens the value"));
}
