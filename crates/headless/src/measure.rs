//! Collects measurements. Every scenario runs in several rounds, and the result is the median of
//! the medians of the rounds: one round that was disturbed does not change it.

use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Results {
    /// Medians and 99th percentiles of the rounds, in milliseconds.
    times: BTreeMap<String, (Vec<f64>, Vec<f64>)>,
    values: BTreeMap<String, (&'static str, f64)>,
}

impl Results {
    /// Measures `work` many times, after it ran some times unmeasured.
    pub fn round<T, E>(
        &mut self,
        name: &str,
        warm_up: usize,
        times: usize,
        mut work: impl FnMut() -> Result<T, E>,
    ) -> Result<(), E> {
        (0..warm_up).try_for_each(|_| work().map(drop))?;
        let mut measured = Vec::with_capacity(times);
        for _ in 0..times {
            let began = Instant::now();
            let result = std::hint::black_box(work())?;
            measured.push(began.elapsed());
            drop(result);
        }
        self.times(name, measured);
        Ok(())
    }
    /// Adds one round that was measured elsewhere.
    pub fn times(&mut self, name: &str, mut measured: Vec<Duration>) {
        measured.sort_unstable();
        let Some(last) = measured.len().checked_sub(1) else { return };
        let ms = |percent: usize| measured[last * percent / 100].as_secs_f64() * 1e3;
        let entry = self.times.entry(name.into()).or_default();
        entry.0.push(ms(50));
        entry.1.push(ms(99));
    }
    /// Something that is not a time.
    pub fn value(&mut self, name: &str, unit: &'static str, value: f64) {
        self.values.insert(name.into(), (unit, value));
    }
    /// How many times longer `a` takes than `b`.
    pub fn ratio(&mut self, name: &str, a: &str, b: &str) {
        if let (Some(a), Some(b)) = (self.median(a), self.median(b)) {
            self.value(name, "times", a / b);
        }
    }
    pub fn median(&self, name: &str) -> Option<f64> {
        self.times.get(name).map(|t| middle(&t.0))
    }

    pub fn to_json(&self) -> String {
        let round = |v: f64| if v < 100.0 { (v * 1e4).round() / 1e4 } else { v.round() };
        let times = self.times.iter().map(|(name, (medians, high))| {
            (name.clone(), json!({ "unit": "ms", "median": round(middle(medians)), "p99": round(middle(high)) }))
        });
        let values =
            self.values.iter().map(|(name, (unit, v))| (name.clone(), json!({ "unit": unit, "median": round(*v) })));
        Value::Object(times.chain(values).collect::<Map<_, _>>()).to_string()
    }
}

fn middle(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[sorted.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_disturbed_round_does_not_count() {
        let mut r = Results::default();
        for ms in [1, 1, 50] {
            r.times("a", vec![Duration::from_millis(ms); 10]);
            r.times("b", vec![Duration::from_millis(2 * ms); 10]);
        }
        r.ratio("b to a", "b", "a");
        assert_eq!(
            r.to_json(),
            r#"{"a":{"median":1.0,"p99":1.0,"unit":"ms"},"b":{"median":2.0,"p99":2.0,"unit":"ms"},"b to a":{"median":2.0,"unit":"times"}}"#
        );
    }
}
