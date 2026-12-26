//! Разовая тяжёлая подготовка запуска в фоновом потоке (#1790): перечисление видеоадаптеров (DXGI, проба
//! Direct3D 12 по каждому адаптеру) и создание счётчиков PDH с их первым сбором. Вместе это сотни миллисекунд,
//! на медленном ПК — секунды, и делать это на UI-потоке до первого показа окна нельзя: окно уже видно, а оно
//! не отвечает. `refresh` забирает готовое и подставляет в `Data`.
use super::{GpuSeries, GpuState};
use crate::{gpu, hw, perf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Готовые адаптеры и счётчики (`None` — PDH не поднялся).
pub(super) type WarmInit = (Vec<GpuState>, Option<perf::Perf>);

pub(super) fn start() -> Receiver<WarmInit> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut adapters = gpu::adapters();
        adapters.extend(gpu::npus(&adapters)); // after the video cards, whose numbers stay as they are
        let gpus = adapters
            .into_iter()
            .map(|a| GpuState { reg: hw::gpu_registry(&a.name, a.npu), adapter: a, util: 0.0, ded_used: 0, shr_used: 0, temp: None, series: GpuSeries::default() })
            .collect();
        let _ = tx.send((gpus, perf::Perf::new()));
    });
    rx
}

/// Что уже готово из фоновой подготовки.
pub(super) enum Ready<T> {
    Pending,
    Done(T),
    Failed, // поток завершился, ничего не прислав (паника в DXGI/D3D12): ждать больше нечего
}

pub(super) fn poll<T>(rx: &Receiver<T>) -> Ready<T> {
    match rx.try_recv() {
        Ok(v) => Ready::Done(v),
        Err(TryRecvError::Empty) => Ready::Pending,
        Err(TryRecvError::Disconnected) => Ready::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poll_tells_pending_from_arrived_and_from_a_finished_worker() {
        let (tx, rx) = mpsc::channel::<WarmInit>();
        assert!(matches!(poll(&rx), Ready::Pending));
        tx.send((vec![], None)).unwrap();
        assert!(matches!(poll(&rx), Ready::Done((gpus, perf)) if gpus.is_empty() && perf.is_none()));
        drop(tx);
        assert!(matches!(poll(&rx), Ready::Failed));
    }
}
