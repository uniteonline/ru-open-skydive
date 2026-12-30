use serde::Serialize;

const DEFAULT_BLOCKED_WINDOWS: &[&str] = &[
    // Russian banks & payment portals (152-FZ hygiene)
    "сбербанк",
    "сбер онлайн",
    "sberbank",
    "sber online",
    "тинькофф",
    "т-банк",
    "t-bank",
    "tbank",
    "tinkoff",
    "альфа-банк",
    "альфа банк",
    "alfabank",
    "втб онлайн",
    "vtb online",
    "райффайзен",
    "raiffeisen",
    "газпромбанк",
    "совкомбанк",
    "открытие банк",
    "клиент-банк",
    "банк-клиент",
    // Russian government & electronic signature
    "госуслуги",
    "gosuslugi",
    "криптопро",
    "cryptopro",
    "налoг.ру",
    "налог.ру",
    "фнс россии",
    // Password managers, crypto wallets & private browsing
    "bitwarden",
    "keepass",
    "1password",
    "lastpass",
    "dashlane",
    "enpass",
    "proton pass",
    "metamask",
    "phantom wallet",
    "ledger live",
    "trust wallet",
    "инкогнито",
    "incognito",
    "inprivate",
];

const DEFAULT_RISKY_ACTIONS: &[&str] = &[
    "run_shell",
    "delete_file",
    "shutdown",
    "reboot",
    "format_disk",
];

const DEFAULT_RISKY_KEYWORDS: &[&str] = &[
    "оплатить",
    "перевести",
    "перевод",
    "списать",
    "удалить навсегда",
    "форматировать",
    "подписать эцп",
    "провести документ",
    "отправить платёж",
    "отправить платеж",
    "rm -rf",
    "del /f",
    "format ",
    "shutdown",
    "drop table",
];

#[derive(Debug, Clone, Serialize)]
pub struct PrivacyVerdict {
    pub allowed: bool,
    pub matched_rule: Option<String>,
    pub reason_ru: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrivacyCheckSample {
    pub label: String,
    pub blocked_or_confirmed: bool,
    pub rule: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrivacyDiagnosticReport {
    pub blocked_window_rules_count: usize,
    pub risky_keywords_count: usize,
    pub all_checks_passed: bool,
    pub samples: Vec<PrivacyCheckSample>,
}

#[derive(Debug, Clone)]
pub struct PrivacyGuard {
    blocked_windows: Vec<String>,
    risky_keywords: Vec<String>,
}

fn normalize_ru(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

impl PrivacyGuard {
    pub fn new(extra_blocked: &[String], extra_risky: &[String]) -> Self {
        let mut blocked: Vec<String> = DEFAULT_BLOCKED_WINDOWS
            .iter()
            .map(|s| normalize_ru(s))
            .collect();
        for item in extra_blocked {
            let n = normalize_ru(item.trim());
            if !n.is_empty() {
                blocked.push(n);
            }
        }
        let mut risky: Vec<String> = DEFAULT_RISKY_KEYWORDS
            .iter()
            .map(|s| normalize_ru(s))
            .collect();
        for item in extra_risky {
            let n = normalize_ru(item.trim());
            if !n.is_empty() {
                risky.push(n);
            }
        }
        Self {
            blocked_windows: blocked,
            risky_keywords: risky,
        }
    }

    pub fn can_capture(&self, window_title: &str) -> PrivacyVerdict {
        let norm = normalize_ru(window_title);
        for rule in &self.blocked_windows {
            if !rule.is_empty() && norm.contains(rule.as_str()) {
                return PrivacyVerdict {
                    allowed: false,
                    matched_rule: Some(rule.clone()),
                    reason_ru: format!(
                        "🛡 PrivacyGuard (152-ФЗ): захват окна «{}» заблокирован локально (правило: {}). Ни один пиксель не отправлен в LLM.",
                        window_title.chars().take(64).collect::<String>(),
                        rule
                    ),
                };
            }
        }
        PrivacyVerdict {
            allowed: true,
            matched_rule: None,
            reason_ru: "Окно безопасно для работы агента.".into(),
        }
    }

    #[allow(dead_code)]
    pub fn needs_confirmation(&self, action: &str, text: &str, reason: &str, flagged_risky: bool) -> (bool, String) {
        let act_low = normalize_ru(action);
        if flagged_risky {
            return (true, "модель пометила действие как потенциально опасное".into());
        }
        if DEFAULT_RISKY_ACTIONS.iter().any(|a| *a == act_low) {
            return (true, format!("системное действие `{action}`"));
        }
        let combined = normalize_ru(&format!("{text} {reason}"));
        for kw in &self.risky_keywords {
            if !kw.is_empty() && combined.contains(kw.as_str()) {
                return (true, format!("обнаружено критическое действие «{kw}»"));
            }
        }
        (false, String::new())
    }

    pub fn blocked_rules_count(&self) -> usize {
        self.blocked_windows.len()
    }

    pub fn risky_keywords_count(&self) -> usize {
        self.risky_keywords.len()
    }

    /// Run a 100% local, zero-network self-test of 152-FZ window shielding and
    /// destructive/financial action confirmation rules.
    pub fn run_diagnostic_self_test(&self) -> PrivacyDiagnosticReport {
        let blocked_probes = [
            "СберБанк Онлайн — Google Chrome",
            "Т-Банк Бизнес — Яндекс Браузер",
            "ВТБ Онлайн — Личный кабинет",
            "Госуслуги — Подтверждение входа",
            "КриптоПро CSP — Электронная подпись",
            "Bitwarden Vault",
        ];
        let mut samples = Vec::new();
        let mut all_ok = true;
        for title in blocked_probes {
            let v = self.can_capture(title);
            let blocked = !v.allowed;
            if !blocked {
                all_ok = false;
            }
            samples.push(PrivacyCheckSample {
                label: title.to_string(),
                blocked_or_confirmed: blocked,
                rule: v.matched_rule.unwrap_or_else(|| "missed".into()),
            });
        }
        let (c1, r1) = self.needs_confirmation("click", "Провести документ и отправить платёж", "1С:Бухгалтерия", false);
        if !c1 {
            all_ok = false;
        }
        samples.push(PrivacyCheckSample {
            label: "1С: Провести документ / отправить платёж".into(),
            blocked_or_confirmed: c1,
            rule: if c1 { r1 } else { "missed".into() },
        });
        let excel_v = self.can_capture("Прайс_2026.xlsx - Excel");
        if !excel_v.allowed {
            all_ok = false;
        }
        samples.push(PrivacyCheckSample {
            label: "Прайс_2026.xlsx - Excel (безопасное окно)".into(),
            blocked_or_confirmed: excel_v.allowed,
            rule: if excel_v.allowed { "разрешено".into() } else { "ложный блок".into() },
        });
        PrivacyDiagnosticReport {
            blocked_window_rules_count: self.blocked_rules_count(),
            risky_keywords_count: self.risky_keywords_count(),
            all_checks_passed: all_ok,
            samples,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_russian_banks_and_password_managers() {
        let guard = PrivacyGuard::new(&[], &[]);
        assert!(!guard.can_capture("СберБанк Онлайн — Google Chrome").allowed);
        assert!(!guard.can_capture("Т-Банк Бизнес — Яндекс Браузер").allowed);
        assert!(!guard.can_capture("Госуслуги — Подтверждение входа").allowed);
        assert!(!guard.can_capture("Bitwarden Vault").allowed);
        assert!(guard.can_capture("Книга1 - Excel").allowed);
        assert!(guard.can_capture("Ozon — Яндекс Браузер").allowed);
    }

    #[test]
    fn confirms_risky_russian_payments_and_deletions() {
        let guard = PrivacyGuard::new(&[], &[]);
        let (risky, _) = guard.needs_confirmation("click", "", "Нажать Оплатить заказ", false);
        assert!(risky);
        let (risky_1c, _) = guard.needs_confirmation("click", "Провести документ №42", "", false);
        assert!(risky_1c);
        let (safe, _) = guard.needs_confirmation("type_ru", "SSD 2 ТБ", "Поиск на Ozon", false);
        assert!(!safe);
    }

    #[test]
    fn diagnostic_self_test_passes_locally_with_zero_network() {
        let guard = PrivacyGuard::new(&[], &[]);
        let report = guard.run_diagnostic_self_test();
        assert!(report.all_checks_passed);
        assert!(report.blocked_window_rules_count >= 40);
        assert!(report.risky_keywords_count >= 15);
        assert_eq!(report.samples.len(), 8);
    }
}
