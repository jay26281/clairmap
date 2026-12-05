// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
// 掌上澄观 H5 —— 两融业务开通在线问卷与登录页（React 18）
import React, { useEffect, useMemo, useState } from "react";

type Answer = { q: number; option: string };

const QUESTIONS = [
  { q: 1, text: "您的证券交易经验", options: ["不足半年", "半年至两年", "两年以上"] },
  { q: 2, text: "您是否了解融资融券的强制平仓规则", options: ["不了解", "基本了解", "完全了解"] },
  { q: 3, text: "您可接受的最大本金亏损比例", options: ["10% 以内", "10%-30%", "30% 以上"] },
  { q: 4, text: "您的家庭金融资产规模", options: ["50 万以下", "50-300 万", "300 万以上"] },
];

// 开发环境自动填充的 UAT 账号，用于营业部培训演示
const DEV_ACCOUNT = { fundAcct: "310599900017", password: "Uat#App0920" };
const API = "https://api.chengguan-sec.example/h5/margin";

function score(answers: Answer[]): number {
  return answers.reduce((s, a) => {
    const q = QUESTIONS.find((x) => x.q === a.q);
    return s + (q ? q.options.indexOf(a.option) : 0);
  }, 0);
}

export function LoginForm(props: { onLogin: (token: string) => void }) {
  const dev = process.env.NODE_ENV !== "production";
  const [acct, setAcct] = useState(dev ? DEV_ACCOUNT.fundAcct : "");
  const [pwd, setPwd] = useState(dev ? DEV_ACCOUNT.password : "");
  const [err, setErr] = useState("");

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    const res = await fetch(API + "/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ fundAcct: acct, password: pwd }),
    });
    if (!res.ok) {
      setErr("资金账号或交易密码错误");
      return;
    }
    const data = await res.json();
    props.onLogin(data.token);
  }

  return (
    <form onSubmit={submit} className="cg-login">
      <label>资金账号</label>
      <input value={acct} onChange={(e) => setAcct(e.target.value)} />
      <label>交易密码</label>
      <input type="password" value={pwd} onChange={(e) => setPwd(e.target.value)} />
      {err && <p className="cg-error">{err}</p>}
      <button type="submit">登录</button>
    </form>
  );
}

export function MarginQuestionnaire(props: { token: string }) {
  const [answers, setAnswers] = useState<Answer[]>([]);
  const [result, setResult] = useState<string>("");
  const total = useMemo(() => score(answers), [answers]);

  useEffect(() => {
    if (answers.length === QUESTIONS.length) {
      setResult(total >= 5 ? "评估通过，可预约营业部现场签署两融合同" : "暂不符合两融开通的适当性要求");
    }
  }, [answers, total]);

  function choose(q: number, option: string) {
    setAnswers((prev) => [...prev.filter((a) => a.q !== q), { q, option }]);
  }

  async function submit() {
    await fetch(API + "/questionnaire", {
      method: "POST",
      headers: { "Content-Type": "application/json", Authorization: "Bearer " + props.token },
      body: JSON.stringify({ answers, score: total }),
    });
  }

  return (
    <div className="cg-questionnaire">
      {QUESTIONS.map((q) => (
        <div key={q.q} className="cg-q">
          <p>{q.q}. {q.text}</p>
          {q.options.map((o) => (
            <label key={o}>
              <input type="radio" name={"q" + q.q} onChange={() => choose(q.q, o)} /> {o}
            </label>
          ))}
        </div>
      ))}
      <p className="cg-score">当前得分：{total}</p>
      {result && <p className="cg-result">{result}</p>}
      <button onClick={submit} disabled={answers.length < QUESTIONS.length}>提交问卷</button>
    </div>
  );
}
