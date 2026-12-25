use crate::Calendar;
use chrono::{Datelike, Local, Months};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{cell::Cell, rc::Rc};

fn fill(calendar: &Calendar, offset: i32) {
    let today = Local::now().date_naive();
    let this_month = today.with_day(1).unwrap();
    let step = Months::new(offset.unsigned_abs());
    let first = if offset < 0 { this_month - step } else { this_month + step };
    let lead = first.weekday().num_days_from_monday() as usize;
    let days = (first + Months::new(1)).signed_duration_since(first).num_days() as usize;
    let mut cells = vec![SharedString::new(); 42];
    for day in 0..days {
        cells[lead + day] = (day + 1).to_string().into();
    }
    calendar.set_month(first.format("%B %Y").to_string().into());
    calendar.set_today(if offset == 0 { (lead + today.day0() as usize) as i32 } else { -1 });
    calendar.set_cells(ModelRc::from(Rc::new(VecModel::from(cells))));
}

pub fn setup(calendar: &Calendar) {
    let offset = Rc::new(Cell::new(0));
    let weak = calendar.as_weak();
    // 0 goes back to this month
    calendar.on_step(move |by| {
        if let Some(calendar) = weak.upgrade() {
            offset.set(if by == 0 { 0 } else { offset.get() + by });
            fill(&calendar, offset.get());
        }
    });
}
