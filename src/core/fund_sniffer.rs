use regex::Regex;
use std::sync::OnceLock;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FundSniffResult {
    pub matched: bool,
    pub code: String,
    pub name: String,
}

const CONTEXT_KEYWORDS: &[&str] = &[
    "基金", "净值", "估值", "持仓", "收益", "涨跌", "定投", "份额", "混合", "ETF", "联接",
    "精选", "重仓", "股票型", "指数", "分红", "理财", "资产", "天天基金", "蚂蚁财富", "招商银行",
];

const FAMOUS_FUNDS: &[&str] = &[
    "易方达", "华夏", "广发", "招商中证白酒", "招商白酒", "中欧医疗", "诺安成长", "景顺长城",
    "富国", "天弘", "汇添富", "南方", "嘉实", "博时", "工银瑞信",
];

pub fn sniff_fund(text: &str) -> FundSniffResult {
    let mut result = FundSniffResult::default();
    if text.trim().is_empty() {
        return result;
    }

    let text_lower = text.to_lowercase();
    let mut has_context = CONTEXT_KEYWORDS
        .iter()
        .any(|kw| text_lower.contains(&kw.to_lowercase()));

    for name in FAMOUS_FUNDS {
        if text_lower.contains(&name.to_lowercase()) {
            result.name = (*name).to_string();
            has_context = true;
            break;
        }
    }

    static CODE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = CODE_RE.get_or_init(|| Regex::new(r"\b(\d{6})\b").ok()) else {
        return result;
    };
    for cap in re.captures_iter(text) {
        let Some(m) = cap.get(1) else { continue };
        let code = m.as_str();
        let p2 = code.get(..2).unwrap_or("");
        let typical = matches!(p2, "00" | "01" | "02" | "15" | "16" | "50" | "51" | "56" | "58" | "96");
        if (typical && has_context) || (has_context && !code.is_empty()) {
            result.matched = true;
            result.code = code.to_string();
            return result;
        }
    }

    if has_context && !result.name.is_empty() {
        result.matched = true;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fund_sniffer() {
        let r = sniff_fund("易方达蓝筹精选混合 005827 净值 1.8234");
        assert!(r.matched);
        assert_eq!(r.code, "005827");
        assert_eq!(r.name, "易方达");

        let r2 = sniff_fund("今天天气不错 123456");
        assert!(!r2.matched);
    }
}
