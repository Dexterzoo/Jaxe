//! Register all mandatory streams together. Only gate new jobs, never a
//! running list or the submitting thread. JOBS is always locked first.
use super::*;

static ACTIVE: OnceLock<bool> = OnceLock::new();
static NEEDED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
pub(super) struct Demand(Vec<usize>);

impl Demand {
    pub(super) fn begin(lists: &[This]) -> Option<Self> {
        if !crate::perf_flags::trial(&ACTIVE, "JAXE_SUBMITTED_FIRST") {
            return None;
        }
        let ids: Vec<_> = lists
            .iter()
            .filter(|p| !p.is_null())
            .map(|&p| p as usize)
            .collect();
        if ids.is_empty() {
            return None;
        }
        let _jobs = lock(&JOBS);
        lock(&NEEDED).extend_from_slice(&ids);
        GIVEN.notify_all();
        Some(Self(ids))
    }
}
impl Drop for Demand {
    fn drop(&mut self) {
        let _jobs = lock(&JOBS);
        let mut pending = lock(&NEEDED);
        for id in &self.0 {
            if let Some(i) = pending.iter().position(|v| v == id) {
                pending.swap_remove(i);
            }
        }
        GIVEN.notify_all();
    }
}

fn pick(ids: impl Iterator<Item = usize>, required: &[usize]) -> Option<usize> {
    if required.is_empty() {
        Some(0)
    } else {
        ids.enumerate()
            .find(|(_, id)| required.contains(id))
            .map(|(i, _)| i)
    }
}
pub(super) fn take(jobs: &mut VecDeque<Job>) -> Option<Job> {
    if jobs.is_empty() || !crate::perf_flags::trial(&ACTIVE, "JAXE_SUBMITTED_FIRST") {
        return jobs.pop_front();
    }
    let i = pick(jobs.iter().map(|j| j.0), &lock(&NEEDED))?;
    jobs.remove(i)
}
#[test]
fn speculative_jobs_resume_when_the_last_waiter_leaves() {
    let jobs = [4, 5, 9];
    assert_eq!(pick(jobs.into_iter(), &[9, 5]), Some(1));
    assert_eq!(pick(jobs.into_iter(), &[7]), None);
    assert_eq!(pick(jobs.into_iter(), &[]), Some(0));
}
