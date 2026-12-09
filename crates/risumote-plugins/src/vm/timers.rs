// Copyright (c) 2026 rusinus12-droid · LIBRA 라이선스 1.0
// 원작자의 명시적 허가 없는 리버스 엔지니어링 · 분석 · 개조 · 재배포를 금지합니다.
// 전문: https://github.com/rusinus12-droid/LIBRA-License/blob/main/LICENSE-1.0.txt
//! VM timer queue.

#[allow(unused_imports)]
use super::*;

/// JS timers, owned by the VM thread. Due timers fire in `(deadline, creation)` order and an
/// interval is re-armed only after its callback returned, so a slow plugin never accumulates a
/// backlog of ticks in front of hook and GUI calls.
#[derive(Default)]
pub(crate) struct TimerQueue {
    pub(crate) heap: BinaryHeap<Reverse<(Instant, u64, u64)>>, // (deadline, seq, timer id)
    pub(crate) live: HashMap<u64, TimerEntry>,
    pub(crate) next_seq: u64,
}

pub(crate) struct TimerEntry {
    pub(crate) seq: u64,
    pub(crate) interval: Option<Duration>,
}

impl TimerQueue {
    pub(crate) fn arm(&mut self, id: u64, delay: Duration, interval: Option<Duration>) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.live.insert(id, TimerEntry { seq, interval });
        self.heap.push(Reverse((Instant::now() + delay, seq, id)));
    }

    pub(crate) fn clear(&mut self, id: u64) {
        self.live.remove(&id);
    }

    pub(crate) fn next_deadline(&mut self) -> Option<Instant> {
        while let Some(&Reverse((at, seq, id))) = self.heap.peek() {
            if self.live.get(&id).is_some_and(|t| t.seq == seq) {
                return Some(at);
            }
            self.heap.pop(); // cleared or re-armed since
        }
        None
    }

    /// Next timer due at `now`. Timers armed at or after `seq_limit` wait for the next turn,
    /// so a `setTimeout(f, 0)` loop cannot starve host messages.
    pub(crate) fn pop_due(
        &mut self,
        now: Instant,
        seq_limit: u64,
    ) -> Option<(u64, Option<Duration>)> {
        if self.next_deadline()? > now {
            return None;
        }
        let &Reverse((_, seq, id)) = self.heap.peek()?;
        if seq >= seq_limit {
            return None;
        }
        self.heap.pop();
        let interval = self.live.get(&id).and_then(|t| t.interval);
        if interval.is_none() {
            self.live.remove(&id);
        }
        Some((id, interval))
    }

    /// Re-arms an interval after its callback ran, unless the callback cleared it.
    pub(crate) fn rearm_interval(&mut self, id: u64, period: Duration) {
        if self.live.contains_key(&id) {
            self.arm(id, period, Some(period));
        }
    }
}
