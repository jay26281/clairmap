//! 照屏幕走长串：来资料、注销、重新导入、合并、拆分、确认、驳回，中间换一次规则。
//! 判法只看每一步前后的屏幕和用户点过什么，不拿名单当参照。

use std::fmt::Write as _;

use clairmap_contracts::entity::{
    DECISION_ENVELOPE_VERSION, DecisionIdentitySupport, DecisionRevision, DecisionSupportMove,
    EntityIdentityKind,
};
use clairmap_contracts::ontology::{EntityType, ONTOLOGY_REVISION, ONTOLOGY_VERSION, Source};

use super::*;
use crate::infra::crypto::keystore::ClientIdentity;

const PROJECT: &str = "0190aaaa-0000-7000-8000-000000000001";
const CLIENT: &str = "0190aaaa-0000-7000-8000-000000000002";

/// 一条证据，写作 `a1`：前面是最初的编号，后面是第几份资料。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ev(u8, u32);

impl std::fmt::Display for Ev {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", char::from(b'a' + self.0), self.1)
    }
}

type Group = BTreeSet<Ev>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    New(Ev),
    Gone(Ev),
    Back(Ev),
    Merge(Ev, Ev),
    Split(Vec<Ev>),
    Confirm(Ev),
    Reject(Ev),
    Upgrade,
}

fn parse(text: &str) -> Vec<Step> {
    let ev = |s: &str| Ev(s.as_bytes()[0] - b'a', s[1..].parse().unwrap());
    text.split(';')
        .map(|step| {
            let words: Vec<_> = step.split_whitespace().collect();
            match words[0] {
                "new" => Step::New(ev(words[1])),
                "gone" => Step::Gone(ev(words[1])),
                "back" => Step::Back(ev(words[1])),
                "merge" => Step::Merge(ev(words[1]), ev(words[2])),
                "split" => Step::Split(words[1..].iter().map(|w| ev(w)).collect()),
                "confirm" => Step::Confirm(ev(words[1])),
                "reject" => Step::Reject(ev(words[1])),
                "upgrade" => Step::Upgrade,
                other => panic!("不认得的一步：{other}"),
            }
        })
        .collect()
}

fn show(steps: &[Step]) -> String {
    let mut out = String::new();
    for step in steps {
        if !out.is_empty() {
            out.push_str("; ");
        }
        match step {
            Step::New(x) => write!(out, "new {x}"),
            Step::Gone(x) => write!(out, "gone {x}"),
            Step::Back(x) => write!(out, "back {x}"),
            Step::Merge(x, y) => write!(out, "merge {x} {y}"),
            Step::Split(m) => {
                out.push_str("split");
                m.iter().try_for_each(|x| write!(out, " {x}"))
            }
            Step::Confirm(x) => write!(out, "confirm {x}"),
            Step::Reject(x) => write!(out, "reject {x}"),
            Step::Upgrade => write!(out, "upgrade"),
        }
        .unwrap();
    }
    out
}

/// 每条证据在哪个编号下、什么状态。看不见的也算，`gone` 另记。
#[derive(Clone, Default, PartialEq, Eq)]
struct Screen {
    at: BTreeMap<Ev, (String, Status)>,
    gone: BTreeSet<Ev>,
}

impl Screen {
    fn visible(&self) -> impl Iterator<Item = Ev> + '_ {
        self.at.keys().copied().filter(|x| !self.gone.contains(x))
    }

    fn group(&self, x: Ev) -> Group {
        self.visible()
            .filter(|y| self.at[y].0 == self.at[&x].0)
            .collect()
    }

    fn state(&self, x: Ev) -> Status {
        self.at[&x].1
    }

    fn groups(&self) -> BTreeMap<Group, Status> {
        self.visible()
            .map(|x| (self.group(x), self.state(x)))
            .collect()
    }
}

#[derive(Clone)]
struct World {
    signer: std::sync::Arc<ClientIdentity>,
    /// 编号的字典序：人工拆出的编号可能大于、也可能小于最初的编号。
    high: [bool; 4],
    known: BTreeMap<Ev, Vec<Stay>>,
    gone: BTreeSet<Ev>,
    log: Vec<VerifiedDecision>,
    clock: u64,
    spread: Spread,
    /// 资料都当成压缩包成员，重新导入会丢掉中间来去的时刻。
    lossy: bool,
    /// 换过规则以后，等用户点的那些。
    held: Option<BTreeSet<String>>,
}

fn op(n: u64) -> String {
    format!("0190aaaa-0000-7000-8000-{n:012x}")
}

fn hlc(wall_ms: u64) -> Hlc {
    Hlc {
        wall_ms,
        counter: 0,
    }
}

fn mention(x: Ev) -> String {
    format!("men_{:016x}{:016x}", x.0, x.1)
}

fn document(x: Ev) -> String {
    format!("doc_{:016x}{:016x}", x.0, x.1)
}

fn signer() -> std::sync::Arc<ClientIdentity> {
    std::sync::Arc::new(ClientIdentity::from_seeds_for_tests(
        CLIENT,
        &[0x11; 32],
        &[0x12; 32],
    ))
}

impl World {
    fn new(start: &[Ev], high: [bool; 4], spread: Spread) -> Self {
        let mut world = Self {
            signer: signer(),
            high,
            known: BTreeMap::new(),
            gone: BTreeSet::new(),
            log: Vec::new(),
            clock: 0,
            spread,
            lossy: false,
            held: None,
        };
        for &x in start {
            world.clock += 1;
            world.come(x, world.clock);
        }
        world
    }

    /// 一份资料来了；`batch` 相同的算一起来。
    fn come(&mut self, x: Ev, batch: u64) {
        let (at, lossy) = (hlc(self.clock), self.lossy);
        let stays = self.known.entry(x).or_default();
        if lossy && let Some(stay) = stays.last_mut() {
            stay.until = None;
            stay.lost = true;
            return;
        }
        stays.push(Stay {
            from: at,
            until: None,
            batch: batch.to_string(),
            lost: false,
        });
    }

    fn basis(&self, base: u8) -> String {
        let head = if self.high.get(usize::from(base)) == Some(&true) {
            'f'
        } else {
            '0'
        };
        format!("ent_{head}{:031x}", base + 1)
    }

    fn support(&self, x: Ev) -> DecisionIdentitySupport {
        DecisionIdentitySupport {
            role: DecisionSupportRole::Direct {},
            evidence: DecisionEvidenceRef {
                mention_id: mention(x),
                document_id: document(x),
                generation: 1,
                revision: DecisionRevision {
                    hlc: self.known[&x][0].from,
                    client_id: CLIENT.to_owned(),
                },
            },
        }
    }

    fn slot(&self, x: Ev) -> SupportSlot {
        let s = self.support(x);
        SupportSlot::new(&self.basis(x.0), &s.evidence, &s.role)
    }

    fn with<R>(&self, f: impl FnOnce(Input<'_>) -> R) -> R {
        let mut identities = Vec::new();
        for base in self.known.keys().map(|x| x.0).collect::<BTreeSet<_>>() {
            let supports: Vec<_> = self
                .known
                .keys()
                .filter(|x| x.0 == base && !self.gone.contains(x))
                .map(|&x| self.support(x))
                .collect();
            if !supports.is_empty() {
                identities.push(DecisionIdentity {
                    id: self.basis(base),
                    entity_type: EntityType::Ip,
                    identity_kind: EntityIdentityKind::Deterministic,
                    canon_v: Some(1),
                    supports,
                });
            }
        }
        let placements: Vec<_> = self
            .known
            .iter()
            .map(|(&x, stays)| Placement {
                slot: self.slot(x),
                document: document(x),
                created: stays[0].from,
                retired: None,
            })
            .collect();
        let documents = self
            .known
            .iter()
            .map(|(&x, stays)| (document(x), stays.clone()))
            .collect();
        f(Input {
            identities: &identities,
            placements: &placements,
            documents: &documents,
            decisions: &self.log,
        })
    }

    fn replay(&self) -> Replay {
        self.with(|input| match &self.held {
            None => replay_before(input),
            Some(held) => replay_after(input, held),
        })
        .unwrap_or_else(|error| panic!("重放停了：{error}"))
    }

    fn settle(&self) -> Option<Settled> {
        let held = self.held.as_ref()?;
        let settled = self
            .with(|input| settle(input, held, self.spread))
            .unwrap_or_else(|error| panic!("重放停了：{error}"));
        Some(settled)
    }

    fn screen(&self) -> Screen {
        match self.settle() {
            Some(settled) => self.draw(&settled.replay, |id| settled.state(id)),
            None => {
                let replay = self.replay();
                self.draw(&replay, |id| state(&replay, id))
            }
        }
    }

    fn draw(&self, replay: &Replay, state: impl Fn(&str) -> Status) -> Screen {
        Screen {
            at: self
                .known
                .keys()
                .map(|&x| {
                    let id = place(replay, &self.slot(x)).to_owned();
                    let state = state(&id);
                    (x, (id, state))
                })
                .collect(),
            gone: self.gone.clone(),
        }
    }

    /// 照产品的写法冻结：同一编号下的全部成员，连同历来的证据。
    /// 换规则以后，已注销的只用来让旧决定成立，不写进新的记录。
    fn members(&self, replay: &Replay, keep: impl Fn(&str) -> bool) -> Vec<DecisionIdentity> {
        let gone: BTreeSet<_> = self.gone.iter().map(|&x| document(x)).collect();
        replay
            .identities
            .values()
            .filter(|i| keep(&i.id))
            .cloned()
            .map(|mut i| {
                if self.held.is_some() {
                    i.supports
                        .retain(|s| !gone.contains(&s.evidence.document_id));
                }
                i
            })
            .collect()
    }

    fn write(&mut self, payload: DecisionPayload) {
        let envelope = DecisionEnvelope {
            schema_version: DECISION_ENVELOPE_VERSION,
            id: op(self.clock),
            project_id: PROJECT.to_owned(),
            ontology_version: ONTOLOGY_VERSION,
            ontology_revision: ONTOLOGY_REVISION,
            hlc: hlc(self.clock),
            client_id: CLIENT.to_owned(),
            seq: self.clock,
            source: Source::Human,
            payload,
            signature: String::new(),
        };
        self.log
            .push(VerifiedDecision::signed_for_tests(envelope, &self.signer));
    }

    /// 走一步。屏幕上点不了的返回 `false`，什么也不改。
    fn act(&mut self, step: &Step, screen: &Screen) -> bool {
        let on = |x: &Ev| screen.at.contains_key(x) && !screen.gone.contains(x);
        let allowed = match step {
            Step::New(x) => !self.known.contains_key(x),
            Step::Gone(x) => on(x) && screen.visible().count() > 1,
            Step::Back(x) => self.gone.contains(x),
            Step::Merge(x, y) => on(x) && on(y) && screen.at[x].0 != screen.at[y].0,
            Step::Split(moved) => {
                moved.iter().all(on) && {
                    let group = screen.group(moved[0]);
                    moved.iter().all(|x| group.contains(x)) && moved.len() < group.len()
                }
            }
            Step::Confirm(x) | Step::Reject(x) => on(x),
            Step::Upgrade => self.held.is_none(),
        };
        if !allowed {
            return false;
        }
        self.clock += 1;
        match step {
            Step::New(x) => {
                self.come(*x, self.clock);
            }
            Step::Gone(x) => {
                self.gone.insert(*x);
                let at = hlc(self.clock);
                self.known.get_mut(x).unwrap().last_mut().unwrap().until = Some(at);
            }
            Step::Back(x) => {
                self.gone.remove(x);
                self.come(*x, self.clock);
            }
            Step::Upgrade => {}
            Step::Merge(x, y) => {
                let replay = self.replay();
                let side = |x| {
                    let root = &screen.at[x].0;
                    self.members(&replay, |id| canonical(&replay, id) == root)
                };
                let (left, right) = (side(x), side(y));
                self.write(DecisionPayload::Merge { left, right });
            }
            Step::Confirm(x) | Step::Reject(x) => {
                let replay = self.replay();
                let root = &screen.at[x].0;
                let members = self.members(&replay, |id| canonical(&replay, id) == root);
                let target = DecisionTarget::Entity { members };
                self.write(if matches!(step, Step::Confirm(_)) {
                    DecisionPayload::Confirm { target }
                } else {
                    DecisionPayload::Reject { target }
                });
            }
            Step::Split(moved) => {
                let replay = self.replay();
                let root = &screen.at[&moved[0]].0;
                let moves: Vec<_> = moved
                    .iter()
                    .map(|&x| {
                        let slot = self.slot(x);
                        let from = replay.assignments.get(&slot);
                        let support = self.support(x);
                        DecisionSupportMove {
                            from_entity_id: from.map_or_else(
                                || slot.basis_entity_id.clone(),
                                |a| a.entity_id.clone(),
                            ),
                            basis_entity_id: slot.basis_entity_id,
                            role: support.role,
                            evidence: support.evidence,
                            previous_operation_id: from.map(|a| a.operation_id.clone()),
                        }
                    })
                    .collect();
                let mut apart = BTreeSet::new();
                for (a, b) in replay.separations.keys() {
                    if canonical(&replay, a) == root {
                        apart.insert(b.as_str());
                    }
                    if canonical(&replay, b) == root {
                        apart.insert(a.as_str());
                    }
                }
                let payload = DecisionPayload::Split {
                    original: self.members(&replay, |id| canonical(&replay, id) == root),
                    separated_from: self.members(&replay, |id| apart.contains(id)),
                    new_entity: DecisionIdentity {
                        id: format!("ent_0190aaaa000070008000{:012x}", self.clock),
                        entity_type: EntityType::Ip,
                        identity_kind: EntityIdentityKind::ManualPartition,
                        canon_v: None,
                        supports: moved.iter().map(|&x| self.support(x)).collect(),
                    },
                    moves,
                };
                self.write(payload);
            }
        }
        true
    }
}

/// 从第一步起记的账：用户点过什么、哪些证据在屏幕上显示过“已驳回”。
#[derive(Clone, Default)]
struct Ledger {
    last: BTreeMap<Ev, Status>,
    shown_rejected: BTreeSet<Ev>,
    clicks: Vec<(Status, Group, bool)>,
    /// 曾经同在一处的。
    mates: BTreeMap<Ev, Group>,
    /// 注销那一刻和谁在一起。
    left_with: BTreeMap<Ev, Group>,
}

/// 不管哪种情形都不许有。其余的只计数，和不注销的同一串动作对照。
const NEVER: &[&str] = &[
    "点了不生效",
    "动了没碰的",
    "拆了没有分开",
    "合并带进了别人",
    "合并：冒出没有过的状态",
    "合并：冒出一个已驳回",
    "来资料或注销改了别人的分组",
    "来资料或注销改了别人的状态",
    "注销改了留下的状态",
    "带动了它落进去的人的状态",
    "没驳回过，变成已驳回",
    "没见过的驳回，一来就看不见",
    "没点过的旧决定生效了",
    "看得见的自己变成看不见",
    "从头算和一步步走不一样",
];

impl Ledger {
    fn see(&mut self, screen: &Screen) {
        for x in screen.visible() {
            let group = screen.group(x);
            if screen.state(x) == Status::Rejected {
                self.shown_rejected.insert(x);
            }
            self.mates.entry(x).or_default().extend(group);
        }
    }

    fn record(&mut self, step: &Step, before: &Screen, after: &Screen) {
        let click = match step {
            Step::Confirm(x) => Some((*x, Status::Confirmed)),
            Step::Reject(x) => Some((*x, Status::Rejected)),
            _ => None,
        };
        if let Some((x, state)) = click {
            let group = before.group(x);
            for old in &mut self.clicks {
                old.2 |= old.0 != state && !old.1.is_disjoint(&group);
            }
            for &x in &group {
                self.last.insert(x, state);
                if state == Status::Confirmed {
                    self.shown_rejected.remove(&x);
                }
            }
            self.clicks.push((state, group, false));
        }
        if let Step::Gone(x) = step {
            self.left_with
                .entry(*x)
                .or_default()
                .extend(before.group(*x));
        }
        self.see(after);
    }

    /// 两套判法都查，返回犯了哪几样。
    fn judge(&self, step: &Step, before: &Screen, after: &Screen) -> Vec<&'static str> {
        let mut bad = Vec::new();
        let touched: Group = match step {
            Step::Merge(x, y) => before.group(*x).union(&before.group(*y)).copied().collect(),
            Step::Split(m) => before.group(m[0]),
            Step::Confirm(x) | Step::Reject(x) => before.group(*x),
            _ => Group::new(),
        };
        let clicked = !touched.is_empty();
        let both: Group = before
            .visible()
            .filter(|x| after.at.contains_key(x) && !after.gone.contains(x))
            .collect();
        for &x in &both {
            let same_group = before.group(x) == after.group(x);
            let (old, new) = (before.state(x), after.state(x));
            if clicked && !touched.contains(&x) && (!same_group || before.at[&x] != after.at[&x]) {
                bad.push("动了没碰的");
            }
            let own = touched.contains(&x) && matches!(step, Step::Reject(_) | Step::Merge(..));
            if old != Status::Rejected
                && new == Status::Rejected
                && !own
                && self.last.get(&x) != Some(&Status::Rejected)
                && !self.shown_rejected.contains(&x)
            {
                bad.push("没驳回过，变成已驳回");
            }
            // 只有点驳回、合进屏幕上已驳回的，才能让看得见的变成看不见。
            let hides = touched.contains(&x)
                && match step {
                    Step::Reject(_) => true,
                    Step::Merge(a, b) => {
                        [a, b].iter().any(|y| before.state(**y) == Status::Rejected)
                    }
                    _ => false,
                };
            if old != Status::Rejected && new == Status::Rejected && !hides {
                bad.push("看得见的自己变成看不见");
            }
        }
        let cut = |s: &Screen| -> BTreeSet<Group> {
            s.groups()
                .into_keys()
                .map(|g| g.intersection(&both).copied().collect::<Group>())
                .filter(|g| !g.is_empty())
                .collect()
        };
        match step {
            Step::Merge(x, y) => {
                let want: Group = touched.clone();
                let got = after.group(*x);
                if got != want {
                    bad.push(if got.is_subset(&want) {
                        "合并没有合上"
                    } else {
                        "合并带进了别人"
                    });
                }
                let state = after.state(*x);
                let sides = [before.state(*x), before.state(*y)];
                if state != Status::Candidate && !sides.contains(&state) {
                    bad.push("合并：冒出没有过的状态");
                    if state == Status::Rejected {
                        bad.push("合并：冒出一个已驳回");
                    }
                }
            }
            Step::Split(moved) => {
                let moved: Group = moved.iter().copied().collect();
                let rest: Group = touched.difference(&moved).copied().collect();
                let groups = after.groups();
                if moved.iter().any(|x| !after.group(*x).is_disjoint(&rest)) {
                    bad.push("拆了没有分开");
                } else if !groups.contains_key(&moved) || !groups.contains_key(&rest) {
                    bad.push("拆开后分组不对");
                }
                let was = before.state(*moved.first().unwrap());
                for side in [&moved, &rest] {
                    let now = after.state(*side.first().unwrap());
                    let mut own = self
                        .clicks
                        .iter()
                        .filter(|(s, t, _)| *s == now && !t.is_disjoint(side))
                        .peekable();
                    if now != Status::Candidate
                        && now != was
                        && own.peek().is_some()
                        && own.all(|(_, _, covered)| *covered)
                    {
                        bad.push("盖过的又冒出来");
                    }
                    if now != Status::Candidate
                        && !self.clicks.iter().any(|(s, t, _)| {
                            *s == now
                                && t.iter().any(|x| side.contains(x) || after.gone.contains(x))
                        })
                    {
                        bad.push("没点过的人带着确认或驳回");
                    }
                }
                if let Some((state, seen, _)) = self
                    .clicks
                    .iter()
                    .rev()
                    .find(|(_, t, _)| !t.is_disjoint(&touched))
                    && *state == was
                    && seen.is_subset(&touched)
                {
                    for (side, other) in [(&moved, &rest), (&rest, &moved)] {
                        if seen.is_subset(side) && after.state(*side.first().unwrap()) != *state {
                            bad.push("决定没跟着看过的证据走");
                        }
                        if seen.is_subset(side)
                            && after.state(*other.first().unwrap()) == *state
                            && !self
                                .clicks
                                .iter()
                                .any(|(s, t, _)| s == state && t != seen && !t.is_disjoint(other))
                        {
                            bad.push("决定留给了没点过的一方");
                        }
                    }
                }
            }
            Step::Confirm(x) | Step::Reject(x) => {
                let want = if matches!(step, Step::Confirm(_)) {
                    Status::Confirmed
                } else {
                    Status::Rejected
                };
                if after.group(*x) != touched || after.state(*x) != want {
                    bad.push("点了不生效");
                }
            }
            Step::New(y) | Step::Back(y) | Step::Gone(y) => {
                if cut(before) != cut(after) {
                    bad.push("来资料或注销改了别人的分组");
                }
                let gone = matches!(step, Step::Gone(_));
                let beside = if gone {
                    before.group(*y)
                } else {
                    after.group(*y)
                };
                for &x in &both {
                    let (old, new) = (&before.at[&x], &after.at[&x]);
                    if old == new {
                        continue;
                    }
                    let fresh =
                        old.0 == new.0 && old.1 == Status::Rejected && new.1 == Status::Candidate;
                    bad.push(if gone && beside.contains(&x) {
                        "注销改了留下的状态"
                    } else if !gone && fresh {
                        "请再看一次"
                    } else if beside.contains(&x) {
                        "带动了它落进去的人的状态"
                    } else {
                        "来资料或注销改了别人的状态"
                    });
                }
                if !gone {
                    self.judge_arrival(*y, before, after, &mut bad);
                }
            }
            Step::Upgrade => {}
        }
        bad.sort_unstable();
        bad.dedup();
        bad
    }

    fn judge_arrival(&self, y: Ev, before: &Screen, after: &Screen, bad: &mut Vec<&'static str>) {
        let family = |x: &&Ev| x.0 == y.0;
        if after.state(y) == Status::Rejected
            && !self.shown_rejected.iter().any(|x| family(&x))
            && !self
                .clicks
                .iter()
                .any(|(s, t, _)| *s == Status::Rejected && t.iter().any(|x| family(&x)))
        {
            bad.push("没见过的驳回，一来就看不见");
        }
        if after.state(y) == Status::Rejected {
            let own: Vec<_> = before.visible().filter(|x| x.0 == y.0).collect();
            if !own.is_empty() && own.iter().all(|&x| before.state(x) != Status::Rejected) {
                bad.push("自己人都没被驳回，它却看不见");
            }
        }
        let mut others = after.group(y);
        others.remove(&y);
        if others.is_empty() || others.iter().any(|x| x.0 == y.0) {
            return;
        }
        let near = |x: Ev| {
            self.mates.get(&x).is_some_and(|m| !m.is_disjoint(&others))
                || self
                    .left_with
                    .get(&x)
                    .is_some_and(|m| !m.is_disjoint(&others))
        };
        if !after.at.keys().any(|&x| x.0 == y.0 && near(x)) {
            bad.push("进了不相干的人");
        } else if before.visible().any(|x| x.0 == y.0)
            && !after.gone.iter().any(|&x| x.0 == y.0 && near(x))
        {
            bad.push("自己人在别处，却进了别人");
        }
    }
}

struct Walk {
    world: World,
    screen: Screen,
    ledger: Ledger,
    taken: Vec<Step>,
    review: Option<Review>,
    /// 上一步从头算出来的作废。
    voided: Vec<Voided>,
    faults: Vec<&'static str>,
}

const START: [Ev; 5] = [Ev(0, 1), Ev(0, 2), Ev(1, 1), Ev(2, 1), Ev(2, 2)];

impl Walk {
    fn new(high: [bool; 4], spread: Spread) -> Self {
        let world = World::new(&START, high, spread);
        let screen = world.screen();
        let mut ledger = Ledger::default();
        ledger.see(&screen);
        Self {
            world,
            screen,
            ledger,
            taken: Vec::new(),
            review: None,
            voided: Vec::new(),
            faults: Vec::new(),
        }
    }

    fn step(&mut self, step: &Step) -> bool {
        if !self.world.act(step, &self.screen) {
            return false;
        }
        self.taken.push(step.clone());
        if *step == Step::Upgrade {
            self.upgrade();
            return true;
        }
        let after = self.world.screen();
        if self.world.held.is_some() {
            self.faults
                .extend(self.ledger.judge(step, &self.screen, &after));
            self.recount(step);
            if self.wakes(&after, step) {
                self.faults.push("没点过的旧决定生效了");
            }
        } else if self.world.gone.is_empty() {
            // 没注销过资料的，新旧两套规则整份结果相同，名单是空的。
            let same = self.world.with(|input| {
                let none = BTreeSet::new();
                let review = review(input).unwrap_or_else(|e| panic!("比不完：{e:?}"));
                replay_before(input).unwrap() == replay_after(input, &none).unwrap()
                    && review.items.is_empty()
                    && review.changes.is_empty()
            });
            if !same && !self.taken.iter().any(|s| matches!(s, Step::Gone(_))) {
                self.faults.push("没注销过却变了");
            }
        }
        self.ledger.record(step, &self.screen, &after);
        self.screen = after;
        true
    }

    /// 每一步都从头算；以前作废过的要原样都在，新添的只能是这一步来的资料。
    fn recount(&mut self, step: &Step) {
        let settled = self.world.settle().unwrap();
        let arrived = matches!(step, Step::New(_) | Step::Back(_));
        let same = settled.voided.starts_with(&self.voided)
            && settled.voided[self.voided.len()..]
                .iter()
                .all(|v| arrived && v.at == hlc(self.world.clock));
        let plain: BTreeMap<_, _> = self.world.with(|input| {
            Log::new(input.decisions)
                .standing(&settled.replay, &[])
                .into_iter()
                .map(|(place, (status, _))| (place, status))
                .collect()
        });
        assert!(plain == settled.replay.entity_states, "和重放定的状态不同");
        if !same {
            self.faults.push("从头算和一步步走不一样");
        }
        self.voided = settled.voided;
    }

    /// 这一步新藏起来的、新合上的，是不是名单里的旧决定造成的：把它们整条拿掉再推，结果应当一样。
    fn wakes(&self, after: &Screen, step: &Step) -> bool {
        let Some(review) = &self.review else {
            return false;
        };
        let listed = review.held();
        if listed.is_empty() || matches!(step, Step::Gone(_)) {
            return false;
        }
        let replay = self.world.replay();
        listed.iter().any(|id| {
            !matches!(
                replay.outcomes.get(id),
                Some(Outcome::Held | Outcome::Pending)
            )
        }) || after.visible().any(|x| {
            after.state(x) == Status::Rejected
                && self.world.with(|input| {
                    let log = Log::new(input.decisions);
                    log.rejected_by(&replay)
                        .get(&after.at[&x].0)
                        .is_some_and(|&rank| listed.contains(&log.ordered[rank].id))
                })
        })
    }

    fn upgrade(&mut self) {
        let before = self.screen.clone();
        let (review, shuffled) = self.world.with(|input| {
            let mut decisions = input.decisions.to_vec();
            decisions.reverse();
            let again = Input {
                decisions: &decisions,
                ..input
            };
            (review(input), review_of(again))
        });
        let review = match review {
            Ok(review) => review,
            Err(error) => panic!("比不完：{error:?}"),
        };
        if review != shuffled {
            self.faults.push("到达次序改了名单");
        }
        self.world.held = Some(review.held());
        let after = self.world.screen();
        let written: BTreeSet<_> = review.changes.iter().map(|c| c.slot.clone()).collect();
        let settled = self.world.settle().unwrap();
        let again = |id: &str| settled.state(id) != state(&settled.replay, id);
        for &x in before.at.keys() {
            let (old, new) = (before.state(x), after.state(x));
            if old != Status::Rejected && new == Status::Rejected {
                self.faults.push("换规则新藏了风险");
            }
            for &y in before.at.keys() {
                if before.at[&x].0 != before.at[&y].0 && after.at[&x].0 == after.at[&y].0 {
                    self.faults.push("换规则把分着的合上了");
                }
            }
            let changed = before.at[&x] != after.at[&x]
                || (!before.gone.contains(&x) && before.group(x) != after.group(x));
            if changed && !written.contains(&self.world.slot(x)) && !again(&after.at[&x].0) {
                self.faults.push("变了却两处都没有");
            }
        }
        // 以前一直在生效的决定，点过以后看到的那几条，换规则后不许散开、也不许丢了状态。
        if self.broken(&before, &after, &review) {
            self.faults.push("原来在生效的被弄断了");
        }
        self.review = Some(review);
        self.voided = settled.voided;
        self.ledger.see(&after);
        self.screen = after;
    }

    fn broken(&self, before: &Screen, after: &Screen, review: &Review) -> bool {
        let old = self.world.replay_as(None);
        let Some(latest) = self
            .world
            .log
            .iter()
            .map(VerifiedDecision::envelope)
            .rev()
            .find(|e| {
                old.outcomes.get(&e.id) == Some(&Outcome::Applied)
                    && !matches!(e.payload, DecisionPayload::Split { .. })
            })
        else {
            return false;
        };
        // 最晚一条生效的决定之后没有别的能解释变化，除非那以后又有拆分。
        if review.items.contains_key(&latest.id)
            || self.world.log.last().map(|d| &d.envelope().id) != Some(&latest.id)
        {
            return false;
        }
        let ids: BTreeSet<_> = identity_refs(&latest.payload)
            .into_iter()
            .map(|i| i.id.as_str())
            .collect();
        let mine: Vec<_> = before
            .visible()
            .filter(|&x| {
                let slot = self.world.slot(x);
                ids.contains(owner(&old, &slot))
                    && identity_refs(&latest.payload)
                        .iter()
                        .flat_map(|i| &i.supports)
                        .any(|s| s.evidence.mention_id == slot.mention_id)
            })
            .collect();
        mine.iter().any(|&x| {
            before.group(x) != after.group(x)
                && mine.iter().any(|&y| {
                    before.at[&x].0 == before.at[&y].0 && after.at[&x].0 != after.at[&y].0
                })
        })
    }
}

impl World {
    fn replay_as(&self, held: Option<BTreeSet<String>>) -> Replay {
        Self {
            held,
            ..self.clone()
        }
        .replay()
    }
}

fn review_of(input: Input<'_>) -> Review {
    review(input).unwrap_or_else(|e| panic!("比不完：{e:?}"))
}

fn run(text: &str) -> Walk {
    let mut walk = Walk::new([false; 4], Spread::Any);
    for step in parse(text) {
        assert!(walk.step(&step), "这一步点不了：{}", show(&[step]));
    }
    walk
}

/// 固定的小型随机数，失败能照种子重走。
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33).unwrap() % n
    }

    fn pick<T: Clone>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.roll(items.len())].clone())
    }
}

fn next(dice: &mut Dice, walk: &Walk) -> Option<Step> {
    let visible: Vec<_> = walk.screen.visible().collect();
    let gone: Vec<_> = walk.screen.gone.iter().copied().collect();
    let x = dice.pick(&visible)?;
    match dice.roll(12) {
        0 | 1 => Some(Step::Reject(x)),
        2 => Some(Step::Confirm(x)),
        3..=5 => {
            let other = |y: &Ev| walk.screen.at[y].0 != walk.screen.at[&x].0;
            let others: Vec<_> = visible.iter().copied().filter(other).collect();
            Some(Step::Merge(x, dice.pick(&others)?))
        }
        6 | 7 => {
            let mut group: Vec<_> = walk.screen.group(x).into_iter().collect();
            if group.len() < 2 {
                return None;
            }
            let keep = dice.roll(group.len() - 1) + 1;
            for _ in 0..keep {
                let at = dice.roll(group.len());
                group.remove(at);
            }
            Some(Step::Split(group))
        }
        8 => {
            let base = u8::try_from(dice.roll(3)).unwrap();
            let n = walk
                .world
                .known
                .keys()
                .filter(|x| x.0 == base)
                .map(|x| x.1)
                .max()?;
            (n < 6).then_some(Step::New(Ev(base, n + 1)))
        }
        9 | 10 => Some(Step::Gone(x)),
        _ => Some(Step::Back(dice.pick(&gone)?)),
    }
}

/// 走一串，出错就把最先犯的那一样和走法交回来。
fn stroll(seed: u64, spread: Spread) -> Walk {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let high = [
        dice.roll(2) == 1,
        dice.roll(2) == 1,
        dice.roll(2) == 1,
        false,
    ];
    let length = 8 + dice.roll(17);
    let upgrade = 1 + dice.roll(length * 2 / 3);
    let mut walk = Walk::new(high, spread);
    let mut tries = 0;
    while walk.taken.len() < length && tries < 400 {
        tries += 1;
        let step = if walk.taken.len() == upgrade {
            Some(Step::Upgrade)
        } else {
            next(&mut dice, &walk)
        };
        if let Some(step) = step {
            walk.step(&step);
        }
    }
    walk
}

fn faults_of(steps: &[Step], high: [bool; 4], spread: Spread) -> BTreeSet<&'static str> {
    let mut walk = Walk::new(high, spread);
    for step in steps {
        walk.step(step);
    }
    walk.faults.into_iter().collect()
}

/// 一步步删，删到再删任何一步就不犯这一样为止。
fn shrink(walk: &Walk, fault: &str) -> Vec<Step> {
    let mut steps = walk.taken.clone();
    let mut at = 0;
    while at < steps.len() {
        let mut fewer = steps.clone();
        fewer.remove(at);
        if faults_of(&fewer, walk.world.high, walk.world.spread).contains(fault) {
            steps = fewer;
            at = 0;
        } else {
            at += 1;
        }
    }
    steps
}

/// 同一串动作，一份资料也不注销。这样也犯的，是归属规则本来就有的，和注销无关。
fn control(steps: &[Step], high: [bool; 4], spread: Spread) -> BTreeSet<&'static str> {
    let kept: Vec<_> = steps
        .iter()
        .filter(|s| !matches!(s, Step::Gone(_) | Step::Back(_)))
        .cloned()
        .collect();
    faults_of(&kept, high, spread)
}

#[derive(Default)]
struct Tally {
    walks: u64,
    steps: usize,
    listed: usize,
    rounds: usize,
    /// 每一样犯了几次；其中不注销也犯的几次；最短的走法。
    faults: BTreeMap<&'static str, (usize, usize, Vec<Step>)>,
}

/// `causes` 时每一样都缩短、都和不注销的对照；平时只管不许有的那几样。
fn survey(seeds: std::ops::Range<u64>, spread: Spread, causes: bool) -> Tally {
    let mut tally = Tally::default();
    for seed in seeds {
        let walk = stroll(seed, spread);
        tally.walks += 1;
        tally.steps += walk.taken.len();
        if let Some(review) = &walk.review {
            tally.listed += usize::from(!review.items.is_empty());
            tally.rounds = tally.rounds.max(review.rounds);
        }
        let faults: BTreeSet<_> = walk
            .faults
            .iter()
            .copied()
            .filter(|fault| causes || NEVER.contains(fault))
            .collect();
        if faults.is_empty() {
            continue;
        }
        let anyway = control(&walk.taken, walk.world.high, spread);
        for fault in faults {
            let entry = tally.faults.entry(fault).or_default();
            entry.0 += 1;
            entry.1 += usize::from(anyway.contains(fault));
            if entry.2.is_empty() || entry.0 <= 3 {
                let short = shrink(&walk, fault);
                if entry.2.is_empty() || short.len() < entry.2.len() {
                    entry.2 = short;
                }
            }
        }
    }
    tally
}

/// 屏幕写成一行：`+` 连着同一个人的证据，`!` 是已驳回，`*` 是已确认。
fn view(walk: &Walk) -> String {
    let groups: Vec<_> = walk
        .screen
        .groups()
        .into_iter()
        .map(|(group, state)| {
            let names: Vec<_> = group.iter().map(Ev::to_string).collect();
            let mark = match state {
                Status::Rejected => "!",
                Status::Confirmed => "*",
                Status::Candidate => "",
            };
            names.join("+") + mark
        })
        .collect();
    groups.join(" | ")
}

fn listed(walk: &Walk) -> Vec<(Kind, Reason)> {
    let mut items: Vec<_> = walk
        .review
        .iter()
        .flat_map(|r| r.items.values())
        .map(|i| (i.kind, i.reason))
        .collect();
    items.sort_by_key(|(kind, reason)| (*reason, format!("{kind:?}")));
    items
}

fn expect(steps: &str, screen: &str, items: &[(Kind, Reason)]) -> Walk {
    let walk = run(steps);
    assert_eq!(view(&walk), screen, "{steps}");
    assert_eq!(listed(&walk), items, "{steps}");
    assert!(walk.faults.is_empty(), "{steps}：{:?}", walk.faults);
    walk
}

const OLD_MERGE: (Kind, Reason) = (Kind::Merge, Reason::Dormant);
const OLD_REJECT: (Kind, Reason) = (Kind::Reject, Reason::Dormant);
const OLD_SPLIT: (Kind, Reason) = (Kind::Split, Reason::Dormant);
const BREAKING: (Kind, Reason) = (Kind::Split, Reason::BreaksLater);

#[test]
fn ers_005_deregistering_after_the_change_only_removes_its_own_evidence() {
    // 注销划入拆分的一份、几份，再导回来。
    expect(
        "upgrade; merge a1 b1; split a1 a2; gone a1",
        "a2 | b1 | c1+c2",
        &[],
    );
    expect(
        "upgrade; merge a1 b1; split a1 a2; gone a1; gone a2",
        "b1 | c1+c2",
        &[],
    );
    expect(
        "upgrade; merge a1 b1; split a1 a2; gone a1; gone a2; back a1",
        "a1 | b1 | c1+c2",
        &[],
    );
    // 合并、确认、驳回各引用了注销的那份。
    expect("upgrade; merge a1 b1; gone b1", "a1+a2 | c1+c2", &[]);
    let walk = expect(
        "upgrade; confirm a1; merge a1 b1; gone a1; gone a2",
        "b1* | c1+c2",
        &[],
    );
    assert_eq!(walk.screen.at[&Ev(1, 1)].0, walk.world.basis(0), "编号不变");
    expect(
        "upgrade; merge a1 b1; reject a1; gone a1; gone b1; back b1",
        "a2+b1! | c1+c2",
        &[],
    );
}

#[test]
fn ers_005_old_dormant_merges_and_rejects_wait_for_the_user() {
    // 合并失效以后，又分别对两边做过决定。
    expect(
        "merge a1 b1; gone a2; confirm a1; reject b1; upgrade",
        "a1* | b1! | c1+c2",
        &[OLD_MERGE],
    );
    // 注销以后再导入，导回原件，来新资料，都不自己生效。
    expect(
        "merge a1 b1; gone a2; gone c2; new b2; upgrade; back a2; new a3",
        "a1+a2+a3 | b1+b2 | c1",
        &[OLD_MERGE],
    );
    expect(
        "reject a1; gone a1; gone a2; upgrade; new a3; back a1",
        "a1+a3 | b1 | c1+c2",
        &[OLD_REJECT],
    );
    // 第一次合并没引用注销的那份，旧规则下一直在生效；失效的拆分不再分开它们，换规则后照样不动。
    expect(
        "merge a1 b1; merge a1 c1; split a1 b1; gone c2; upgrade",
        "a1+a2+b1 | c1",
        &[OLD_MERGE, OLD_SPLIT],
    );
    // 两次合并和一次把两人搬到一起的拆分都引用了它，都在等。
    let walk = expect(
        "merge a1 c1; merge a1 b1; split a1 b1; gone c2; upgrade",
        "a1+a2 | b1 | c1",
        &[OLD_MERGE, OLD_MERGE, OLD_SPLIT],
    );
    let review = walk.review.as_ref().unwrap();
    let document = document(Ev(2, 2));
    assert_eq!(review.groups().len(), 1);
    assert_eq!(review.groups()[&Some(document.as_str())].len(), 3);
    // 只合并，驳回另外等。
    expect(
        "merge a1 c1; reject a1; gone c2; upgrade; merge a1 c1",
        "a1+a2+c1 | b1",
        &[OLD_MERGE, OLD_REJECT],
    );
    // 第三个人不跟着进来。
    expect(
        "merge c1 b1; merge a1 c1; gone c2; split a1; merge a1 c1; upgrade; merge a2 c1",
        "a1+a2+c1 | b1",
        &[OLD_MERGE, OLD_MERGE],
    );
}

#[test]
fn ers_005_held_split_keeps_its_id_but_moves_nothing() {
    let steps = "merge a1 c1; split a1 c1 c2; confirm a1; gone a2; upgrade";
    let walk = expect(steps, "a1 | b1 | c1+c2", &[OLD_MERGE, OLD_SPLIT]);
    assert_eq!(walk.review.as_ref().unwrap().idle_confirms.len(), 1);
    expect(
        &format!("{steps}; split c1"),
        "a1 | b1 | c1 | c2",
        &[OLD_MERGE, OLD_SPLIT],
    );
    // 以它为前序、只搬一处的旧拆分照常生效，接到它的前序上。
    expect(
        "merge a1 c1; split a1 c1 c2; split c1; gone a2; upgrade; back a2",
        "a1+a2 | b1 | c1 | c2",
        &[OLD_MERGE, OLD_SPLIT],
    );
}

#[test]
fn ers_005_revived_split_must_not_break_a_later_decision_in_force() {
    for (later, screen) in [
        ("merge a1 b1", "a1+a3+b1 | c1+c2"),
        ("reject a1", "a1+a3! | b1 | c1+c2"),
        ("confirm a1", "a1+a3* | b1 | c1+c2"),
    ] {
        expect(
            &format!("new a3; split a1; gone a2; {later}; upgrade"),
            screen,
            &[BREAKING],
        );
    }
    expect(
        "split a1; gone a2; merge a1 b1; upgrade",
        "a1+b1 | c1+c2",
        &[BREAKING],
    );
    // 后面没有别的决定的，自己生效，写进回执。
    let walk = expect(
        "new a3; split a1; gone a2; upgrade",
        "a1 | a3 | b1 | c1+c2",
        &[],
    );
    assert!(!walk.review.as_ref().unwrap().changes.is_empty());
}

#[test]
fn ers_005_reject_covers_only_people_seen_when_clicked() {
    // 甲1甲2 和乙1 合着，拆出甲1，注销甲2，驳回剩下的，再来甲3。
    let steps = "upgrade; merge a1 b1; split a1; gone a2; reject b1";
    let shown = |more: &str, screen: &str| {
        let walk = run(&format!("{steps}{more}"));
        assert_eq!(view(&walk), screen);
        assert!(
            !walk.faults.iter().any(|f| NEVER.contains(f)),
            "{:?}",
            walk.faults
        );
    };
    shown("", "a1 | b1! | c1+c2");
    shown("; new a3", "a1 | a3+b1 | c1+c2");
    shown("; back a2", "a1 | a2+b1 | c1+c2");
    shown("; new a3; reject b1", "a1 | a3+b1! | c1+c2");
    // 看着驳回的，它的新资料照样不显示。
    expect(
        "upgrade; reject b1; gone b1; new b2",
        "a1+a2 | b2! | c1+c2",
        &[],
    );
}

#[test]
fn ers_005_scattered_own_people_need_another_look_unless_all_rejected() {
    let steps = parse("upgrade; split a1; reject a1; reject a2; new a3");
    for (spread, screen) in [
        (Spread::Any, "a1! | a2+a3 | b1 | c1+c2"),
        (Spread::Mixed, "a1! | a2+a3! | b1 | c1+c2"),
    ] {
        let mut walk = Walk::new([false; 4], spread);
        for step in &steps {
            assert!(walk.step(step));
        }
        assert_eq!(view(&walk), screen);
    }
}

#[test]
fn ers_005_missing_documents_still_hold_the_whole_decision() {
    // b1 还没到：它不在册，也没有注销过。
    let review = |gone: &[Ev]| {
        let mut world = run("merge a1 b1; reject c1").world;
        world.gone.extend([Ev(1, 1)].iter().chain(gone));
        world.with(|input| {
            let mut documents = input.documents.clone();
            documents.remove(&document(Ev(1, 1)));
            for &x in gone {
                documents.get_mut(&document(x)).unwrap()[0].until = Some(hlc(99));
            }
            let input = Input {
                documents: &documents,
                ..input
            };
            let after = replay_after(input, &BTreeSet::new()).unwrap();
            assert_eq!(after.outcomes[&op(6)], Outcome::Pending);
            review_of(input)
        })
    };
    assert!(review(&[]).items.is_empty(), "补来以后照常生效，不用问");
    // 再注销一份：补来也救不活，要等用户点。
    assert_eq!(review(&[Ev(0, 2)]).items[&op(6)].reason, Reason::Dormant);
}

/// 改成“请再看一次”以后，旧驳回不会自己回来：合并、注销、再拆、重新导入、再来资料都一样。
#[test]
fn ers_005_a_reject_once_asked_again_never_comes_back() {
    let steps = "reject c2; upgrade; split c1; new c3";
    for spread in [Spread::Any, Spread::Mixed] {
        for (more, screen) in [
            ("", "a1+a2 | b1 | c1 | c2+c3"),
            ("; merge c1 c2", "a1+a2 | b1 | c1+c2+c3"),
            ("; gone c1", "a1+a2 | b1 | c2+c3"),
            ("; gone c3", "a1+a2 | b1 | c1 | c2"),
            ("; gone c3; merge c1 c2", "a1+a2 | b1 | c1+c2"),
            ("; gone c3; merge c1 c2; back c3", "a1+a2 | b1 | c1+c2+c3"),
            ("; split c2", "a1+a2 | b1 | c1 | c2 | c3"),
            ("; gone c1; back c1", "a1+a2 | b1 | c1 | c2+c3"),
            ("; gone c1; merge c2 b1; back c1", "a1+a2 | b1+c2+c3 | c1"),
            ("; new c4", "a1+a2 | b1 | c1 | c2+c3+c4"),
            ("; merge c1 c2; new c4", "a1+a2 | b1 | c1+c2+c3+c4"),
            // 合回去再点一次，以后来的不再问。
            ("; merge c1 c2; reject c1", "a1+a2 | b1 | c1+c2+c3!"),
            (
                "; merge c1 c2; reject c1; new c4",
                "a1+a2 | b1 | c1+c2+c3+c4!",
            ),
            // 和未确认的一样，合进谁就照谁的。
            ("; confirm b1; merge b1 c2", "a1+a2 | b1+c2+c3* | c1"),
            ("; reject b1; merge b1 c2", "a1+a2 | b1+c2+c3! | c1"),
        ] {
            let mut walk = Walk::new([false; 4], spread);
            for step in parse(&format!("{steps}{more}")) {
                assert!(walk.step(&step), "点不了：{more}");
            }
            assert_eq!(view(&walk), screen, "{spread:?} {more}");
            assert!(
                !walk.faults.iter().any(|f| NEVER.contains(f)),
                "{more}：{:?}",
                walk.faults
            );
        }
    }
    // 没拆过、没合过的，照旧跟着驳回，一次也不问。
    for steps in [
        "upgrade; reject c1; new c3; gone c1; back c1; new c4",
        "reject c1; new c3; upgrade; new c4",
    ] {
        let walk = run(steps);
        assert_eq!(view(&walk), "a1+a2 | b1 | c1+c2+c3+c4!", "{steps}");
        assert!(walk.voided.is_empty(), "{steps}");
    }
}

/// 点驳回以前就注销了的不算散着；以后才注销的仍算。问过、用户又点了驳回，就不再问。
#[test]
fn ers_005_asking_again_stops_after_the_user_rejects_again() {
    for spread in [Spread::Any, Spread::Mixed] {
        for (steps, screen, asked) in [
            (
                "upgrade; split c1; gone c1; reject c2; new c4; new c5",
                "a1+a2 | b1 | c2+c4+c5!",
                0,
            ),
            (
                "reject c2; upgrade; split c1; new c3; gone c1; new c4",
                "a1+a2 | b1 | c2+c3+c4",
                1,
            ),
            // 点了以后才注销，散过抹不掉。
            (
                "reject c2; upgrade; split c1; gone c1; new c3",
                "a1+a2 | b1 | c2+c3",
                1,
            ),
            // 重新导入的只看它落进的那一组。
            (
                "upgrade; split c1; gone c1; reject c2; new c4; new c5; back c1",
                "a1+a2 | b1 | c1 | c2+c4+c5!",
                0,
            ),
            (
                "upgrade; split c1; gone c1; reject c2; new c4; new c5; back c1; new c6",
                "a1+a2 | b1 | c1 | c2+c4+c5+c6",
                1,
            ),
            (
                "upgrade; split c1; gone c1; reject c2; new c4; back c1; new c6; reject c2; new c5",
                "a1+a2 | b1 | c1 | c2+c4+c5+c6!",
                1,
            ),
            // 又拆过，就是新的一问。
            (
                "upgrade; split c1; reject c2; new c3; reject c2; split c3; new c4",
                "a1+a2 | b1 | c1 | c2+c4 | c3",
                2,
            ),
            // 来的时候没散、跟着已驳回的，以后再拆不回头问。
            (
                "upgrade; reject c2; new c3; split c1",
                "a1+a2 | b1 | c1 | c2+c3!",
                0,
            ),
        ] {
            let mut walk = Walk::new([false; 4], spread);
            for step in parse(steps) {
                assert!(walk.step(&step), "点不了：{steps}");
            }
            assert_eq!(view(&walk), screen, "{spread:?} {steps}");
            assert_eq!(walk.voided.len(), asked, "{spread:?} {steps}");
            assert!(
                !walk.faults.iter().any(|f| NEVER.contains(f)),
                "{steps}：{:?}",
                walk.faults
            );
        }
    }
}

#[test]
fn ers_005_a_batch_gives_the_same_result_in_any_order() {
    // 丙散在两处、都已驳回；甲没被看见过，一来就让丙的一处改成未确认。
    let steps =
        "upgrade; merge a1 b1; split a1; gone a2; split c1; merge b1 c1; reject b1; reject c2";
    let batch = [Ev(2, 3), Ev(0, 3), Ev(1, 2)];
    for spread in [Spread::Any, Spread::Mixed] {
        let mut results = Vec::new();
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut walk = Walk::new([false; 4], spread);
            for step in parse(steps) {
                assert!(walk.step(&step), "点不了：{steps}");
            }
            let id = walk.world.clock;
            for i in order {
                walk.world.clock += 1;
                walk.world.come(batch[i], id);
            }
            walk.screen = walk.world.screen();
            results.push(view(&walk));
        }
        assert!(results.iter().all(|r| *r == results[0]), "{results:?}");
        assert_eq!(results[0], "a1 | a3+b1+b2+c1 | c2+c3", "{spread:?}");
    }
}

/// 重抽、重新解析、换规则版本都不是来资料：不因此问，也不让问过的回来。
#[test]
fn ers_005_reading_a_document_again_is_not_an_arrival() {
    let again = |steps: &str, old: Ev| {
        let world = run(steps).world;
        world.with(|input| {
            let mut placements = input.placements.to_vec();
            let now = hlc(world.clock + 1);
            let was = placements
                .iter_mut()
                .find(|p| p.document == document(old))
                .unwrap();
            was.retired = Some(now);
            let mut fresh = was.clone();
            fresh.slot.mention_id = mention(Ev(old.0, 99));
            fresh.created = now;
            fresh.retired = None;
            let slot = fresh.slot.clone();
            placements.push(fresh);
            let input = Input {
                placements: &placements,
                ..input
            };
            let settled = settle(input, &BTreeSet::new(), Spread::Any).unwrap();
            (
                settled.state(place(&settled.replay, &slot)),
                settled.voided.len(),
            )
        })
    };
    // 拆出去的那份重新读出来，落回已驳回的一组，和现在一样。
    assert_eq!(
        again("upgrade; reject c2; split c1", Ev(2, 1)),
        (Status::Rejected, 0)
    );
    // 问过的，那份资料重新读一遍也不回去。
    assert_eq!(
        again("upgrade; reject c2; split c1; new c3", Ev(2, 3)),
        (Status::Candidate, 1)
    );
}

/// 压缩包成员丢了中间来去的时刻：拆过的人按散过算；从没拆过的，驳回时见过就不问。
#[test]
fn ers_005_a_lost_arrival_asks_only_people_split_or_never_seen() {
    for (steps, screen, asked) in [
        // 第一次来时没散、照旧跟着；拆开以后又来过，那个时刻丢了。
        (
            "upgrade; reject c2; new c3; gone c3; split c1; back c3",
            "a1+a2 | b1 | c1 | c2+c3",
            true,
        ),
        (
            "upgrade; reject c2; new c3; gone c3; split c1; back c3; merge c1 c2",
            "a1+a2 | b1 | c1+c2+c3",
            true,
        ),
        // 点驳回时不在、没被看见过的，回来要问；没回来的不问。
        (
            "upgrade; merge a1 b1; gone a1; gone a2; reject b1; back a1",
            "a1+b1 | c1+c2",
            true,
        ),
        (
            "upgrade; merge a1 b1; gone a1; back a1; gone a1; gone a2; reject b1; new b2",
            "b1+b2! | c1+c2",
            false,
        ),
        (
            "upgrade; reject c2; new c3; gone c3; back c3; new c4",
            "a1+a2 | b1 | c1+c2+c3+c4!",
            false,
        ),
        (
            "upgrade; merge b1 c2; reject c2; new c3; gone c3; back c3; new c4",
            "a1+a2 | b1+c1+c2+c3+c4!",
            false,
        ),
    ] {
        let mut world = World::new(&START, [false; 4], Spread::Mixed);
        world.lossy = true;
        for step in parse(steps) {
            let screen = world.screen();
            assert!(world.act(&step, &screen), "点不了：{steps}");
            if step == Step::Upgrade {
                world.held = Some(BTreeSet::new());
            }
        }
        let mut walk = Walk::new([false; 4], Spread::Mixed);
        walk.screen = world.screen();
        assert_eq!(view(&walk), screen, "{steps}");
        assert_eq!(!world.settle().unwrap().voided.is_empty(), asked, "{steps}");
    }
}

/// 旧规则的结论写死在这里。这条红了，说明冻结的那份被改动了。
#[test]
fn ers_005_frozen_rules_keep_their_recorded_conclusions() {
    for (steps, screen) in [
        ("merge a1 b1; reject a1; gone b1", "a1+a2 | c1+c2"),
        ("merge a1 b1; split a1; gone a2", "a1 | b1 | c1+c2"),
        ("merge a1 b1; split a1 a2; gone a1", "a2 | b1 | c1+c2"),
        ("split a1; gone a2; new a3", "a1+a3 | b1 | c1+c2"),
        ("confirm a1; merge a1 b1; gone a1; gone a2", "b1 | c1+c2"),
        ("reject a1; merge a1 b1; split a1 a2", "a1+a2 | b1! | c1+c2"),
        (
            "merge a1 b1; reject a1; gone c1; back c1",
            "a1+a2+b1! | c1+c2",
        ),
        ("merge a1 b1; gone b1; back b1", "a1+a2+b1 | c1+c2"),
    ] {
        assert_eq!(view(&run(steps)), screen, "{steps}");
    }
}

/// 证据同样只认在册的，冻结的那份和产品现在的重放逐步相同，注销过资料的也一样。
#[test]
fn ers_005_frozen_rules_match_the_replay_in_use() {
    let mut gone = 0;
    for seed in 1..301 {
        let plan = stroll(seed, Spread::Any);
        let mut walk = Walk::new(plan.world.high, Spread::Any);
        for step in plan.taken.iter().filter(|s| **s != Step::Upgrade) {
            if !walk.step(step) {
                continue;
            }
            walk.world.with(|input| {
                let now = replay::replay(
                    ReplayInput {
                        identities: input.identities,
                        evidence: &witnesses(input, |p| p == Some(Presence::Present)),
                        relations: &BTreeSet::new(),
                    },
                    input.decisions,
                );
                assert!(replay_before(input) == now, "{}", show(&walk.taken));
            });
        }
        gone += usize::from(!walk.screen.gone.is_empty());
    }
    assert!(gone > 50, "几乎没有注销过资料的，没有测到东西");
}

#[test]
fn ers_005_random_walks_never_wake_old_decisions_or_touch_others() {
    for spread in [Spread::Any, Spread::Mixed] {
        let tally = survey(1..301, spread, false);
        assert!(tally.listed > 50, "名单几乎都是空的，没有测到东西");
        for (fault, (n, _, steps)) in tally.faults {
            assert!(
                !NEVER.contains(&fault),
                "{fault}：{n} 串，最短 {}",
                show(&steps)
            );
        }
    }
}

/// 两种写法各要用户多点几次：驳回过的被改成未确认，就当场再驳回一次。
#[test]
#[ignore = "长量随机，手动跑"]
fn ers_005_count_extra_clicks_for_both_spreads() {
    for (spread, lossy) in [
        (Spread::Any, false),
        (Spread::Mixed, false),
        (Spread::Mixed, true),
    ] {
        let (mut clicks, mut walks_with, mut hidden) = (0, 0, 0);
        for seed in 1..walk_count() + 1 {
            // 动作取自同一批长串，两种写法走的是同一串。
            let plan = stroll(seed, Spread::Any);
            let mut walk = Walk::new(plan.world.high, spread);
            walk.world.lossy = lossy;
            let mut own = 0;
            for step in &plan.taken {
                let before = walk.screen.clone();
                if !walk.step(step) {
                    continue;
                }
                let again: Vec<_> = before
                    .visible()
                    .filter(|x| {
                        walk.screen.at.get(x).is_some_and(|now| {
                            !walk.screen.gone.contains(x)
                                && before.at[x].1 == Status::Rejected
                                && *now == (before.at[x].0.clone(), Status::Candidate)
                        })
                    })
                    .collect();
                if matches!(step, Step::New(_) | Step::Back(_) | Step::Upgrade) {
                    for x in again {
                        if walk.screen.state(x) == Status::Candidate {
                            own += usize::from(walk.step(&Step::Reject(x)));
                        }
                    }
                }
            }
            clicks += own;
            walks_with += usize::from(own > 0);
            hidden += usize::from(walk.faults.iter().any(|f| {
                [
                    "没驳回过，变成已驳回",
                    "没见过的驳回，一来就看不见",
                    "看得见的自己变成看不见",
                ]
                .contains(f)
            }));
        }
        println!(
            "{spread:?}，时刻全丢 {lossy}：多点 {clicks} 次，牵到 {walks_with} 串；没驳回过却看不见 {hidden} 串"
        );
    }
}

/// 比名单的开销：2,000 份资料，几百条决定。
#[test]
#[ignore = "量开销，手动跑"]
fn ers_005_measure_review_cost() {
    for decisions in [100_u32, 400, 1_000] {
        let start: Vec<_> = (0..250_u8)
            .flat_map(|base| (1..=8).map(move |n| Ev(base, n)))
            .collect();
        let mut world = World::new(&start, [false; 4], Spread::Mixed);
        let mut dice = Dice(7);
        let mut screen = world.screen();
        let mut done = 0;
        while done < decisions {
            let base = u8::try_from(dice.roll(250)).unwrap();
            let x = Ev(base, u32::try_from(dice.roll(8)).unwrap() + 1);
            let step = match dice.roll(4) {
                0 => Step::Merge(x, Ev(base ^ 1, 1)),
                1 => Step::Split(vec![x]),
                2 => Step::Confirm(x),
                _ => Step::Reject(x),
            };
            if world.act(&step, &screen) {
                done += 1;
                screen = world.screen();
            }
        }
        for n in 0..20 {
            let step = Step::Gone(Ev(n * 12, 1));
            assert!(world.act(&step, &screen));
        }
        let clock = std::time::Instant::now();
        let one = world.replay();
        let single = clock.elapsed();
        let clock = std::time::Instant::now();
        let review = world.with(review_of);
        println!(
            "{decisions} 条：重放一遍 {single:?}，比名单 {:?}，{} 轮，名单 {} 条，编号 {}",
            clock.elapsed(),
            review.rounds,
            review.items.len(),
            one.identities.len()
        );
    }
}

fn walk_count() -> u64 {
    std::env::var("CLAIRMAP_REVIEW_WALKS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(5_000)
}

/// 本机走长量：`CLAIRMAP_REVIEW_WALKS=20000 cargo test … -- --ignored --nocapture`。
#[test]
#[ignore = "长量随机，手动跑"]
fn ers_005_long_walks_report_every_fault() {
    for spread in [Spread::Any, Spread::Mixed] {
        let tally = survey(1..walk_count() + 1, spread, true);
        println!(
            "{spread:?}：{} 串 {} 步，名单不空 {}，最多 {} 轮",
            tally.walks, tally.steps, tally.listed, tally.rounds
        );
        for (fault, (n, anyway, steps)) in tally.faults {
            println!(
                "  {fault}：{n}，其中不注销也这样 {anyway}；{}",
                show(&steps)
            );
        }
    }
}
