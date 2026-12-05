// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! qapi-riskguard：量化网关前置风控（申报速率、撤单率、单票集中度）
//! 晏子豪 2026-09，配合程序化交易报告登记值做限速
use std::collections::HashMap;
use std::time::{Duration, Instant};

const REDIS_URL: &str = "redis://:Qapi#Redis77@10.51.40.53:6379/3";
const DEFAULT_RPS: u32 = 50;
const MAX_CANCEL_RATIO: f64 = 0.6;
const WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct ClientLimit {
    pub fund_acct: String,
    pub max_rps: u32,
    pub max_single_pct: f64,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Pass,
    RateLimited,
    CancelRatio(f64),
    Concentration(String),
}

struct Window {
    start: Instant,
    count: u32,
}

pub struct RiskGuard {
    limits: HashMap<String, ClientLimit>,
    windows: HashMap<String, Window>,
    orders: HashMap<String, u64>,
    cancels: HashMap<String, u64>,
}

impl RiskGuard {
    pub fn new(limits: Vec<ClientLimit>) -> Self {
        let mut m = HashMap::new();
        for l in limits {
            m.insert(l.fund_acct.clone(), l);
        }
        RiskGuard { limits: m, windows: HashMap::new(), orders: HashMap::new(), cancels: HashMap::new() }
    }

    fn rps_of(&self, acct: &str) -> u32 {
        self.limits.get(acct).map(|l| l.max_rps).unwrap_or(DEFAULT_RPS)
    }

    pub fn on_order(&mut self, acct: &str, sec: &str, value: f64, holding: &HashMap<String, f64>) -> Verdict {
        let limit = self.rps_of(acct);
        let now = Instant::now();
        let w = self.windows.entry(acct.to_string()).or_insert(Window { start: now, count: 0 });
        if now.duration_since(w.start) > WINDOW {
            w.start = now;
            w.count = 0;
        }
        w.count += 1;
        if w.count > limit {
            return Verdict::RateLimited;
        }
        if let Some(l) = self.limits.get(acct) {
            let total: f64 = holding.values().sum::<f64>() + value;
            let single = holding.get(sec).copied().unwrap_or(0.0) + value;
            if total > 0.0 && single / total > l.max_single_pct {
                return Verdict::Concentration(sec.to_string());
            }
        }
        *self.orders.entry(acct.to_string()).or_insert(0) += 1;
        Verdict::Pass
    }

    pub fn on_cancel(&mut self, acct: &str) -> Verdict {
        let c = self.cancels.entry(acct.to_string()).or_insert(0);
        *c += 1;
        let o = *self.orders.get(acct).unwrap_or(&1) as f64;
        let ratio = *c as f64 / o.max(1.0);
        if o >= 100.0 && ratio > MAX_CANCEL_RATIO {
            return Verdict::CancelRatio(ratio);
        }
        Verdict::Pass
    }

    pub fn reset_day(&mut self) {
        self.orders.clear();
        self.cancels.clear();
        self.windows.clear();
    }
}

pub fn redis_url() -> &'static str {
    REDIS_URL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_kicks_in() {
        let mut g = RiskGuard::new(vec![ClientLimit { fund_acct: "880100023417".into(), max_rps: 3, max_single_pct: 1.0 }]);
        let h = HashMap::new();
        for _ in 0..3 {
            assert_eq!(g.on_order("880100023417", "600137", 1000.0, &h), Verdict::Pass);
        }
        assert_eq!(g.on_order("880100023417", "600137", 1000.0, &h), Verdict::RateLimited);
    }

    #[test]
    fn concentration_blocks() {
        let mut g = RiskGuard::new(vec![ClientLimit { fund_acct: "880100031952".into(), max_rps: 100, max_single_pct: 0.3 }]);
        let mut h = HashMap::new();
        h.insert("000731".to_string(), 50_000.0);
        h.insert("600212".to_string(), 50_000.0);
        assert_eq!(g.on_order("880100031952", "000731", 20_000.0, &h), Verdict::Concentration("000731".into()));
    }
}
