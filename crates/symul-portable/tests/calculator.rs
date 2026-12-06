use symul_portable::calculator::{Calculation, calculate, claims_input};

fn result(input: &str, expected: &str) {
    assert_eq!(
        calculate(input),
        Calculation::Result(expected.to_owned()),
        "{input}",
    );
}

#[test]
fn explicit_prefix_distinguishes_normal_input_from_a_claimed_invalid_draft() {
    for input in ["", "7+4", " =7+4", "https://example.test/?x=7+4", "＝7+4"] {
        assert!(!claims_input(input), "{input}");
        assert_eq!(calculate(input), Calculation::NotCalculator, "{input}");
    }
    for input in ["=", "= ", "=\t", "=https://example.test/"] {
        assert!(claims_input(input), "{input}");
        assert_eq!(calculate(input), Calculation::Invalid, "{input}");
    }
}

#[test]
fn precedence_associativity_parentheses_and_single_unary_sign_are_conventional() {
    result("=7+4*2", "15");
    result("=(7+4)*2", "22");
    result("=8/4/2", "1");
    result("=18-3-2", "13");
    result("=2*-3 + +4", "-2");
    result("=-(2 + 5) / .5", "-14");
    result("=\t 1. + 0.25 \t", "1.25");
}

#[test]
fn display_is_plain_bounded_and_canonical_even_near_zero() {
    result("=0.1+0.2", "0.3");
    result("=1/3", "0.3333333333");
    result("=0002.5000", "2.5");
    result("=-0", "0");
    result("=-0.000000000001", "0");
    result("=-1000000000000", "-1000000000000");
    result("=-999999999999.5", "-999999999999.5");
    result("=1/10000000000", "0.0000000001");
}

#[test]
fn malformed_or_trailing_input_is_never_partially_consumed() {
    for input in [
        "=.",
        "=. .",
        "=1.2.3",
        "=1 2",
        "=1 +",
        "=1/*2",
        "=(1",
        "=1)",
        "=()",
        "=2(3)",
        "=--1",
        "=+ +1",
        "=1+2garbage",
        "=1\n",
        "=1\r",
        "=1\0",
        "=2 × 2",
        "=2 − 2",
        "=٢+٢",
        "=1\u{00a0}+1",
        "=2^3",
        "=2**3",
        "=1e6",
        "=sqrt(4)",
        "=NaN",
        "=Infinity",
    ] {
        assert_eq!(calculate(input), Calculation::Invalid, "{input:?}");
    }
}

#[test]
fn division_by_either_zero_and_out_of_range_intermediates_are_invalid() {
    for input in [
        "=1/0",
        "=1/(-0)",
        "=0/0",
        "=1000000000001",
        "=1000000*1000001",
        "=1000000000000+1-1",
        "=1/.00000000000001",
    ] {
        assert_eq!(calculate(input), Calculation::Invalid, "{input}");
    }
    result("=1000000*1000000", "1000000000000");
}

#[test]
fn input_token_and_nesting_limits_have_distinct_boundaries() {
    result(&format!("=1{}", " ".repeat(94)), "1");
    assert_eq!(
        calculate(&format!("=1{}", " ".repeat(95))),
        Calculation::Invalid,
    );

    // One unary sign, 24 numbers and 23 binary operators uses 48 tokens.
    result(&format!("=+1{}", "+1".repeat(23)), "24");
    assert_eq!(
        calculate(&format!("=1{}", "+1".repeat(24))),
        Calculation::Invalid,
    );

    result(&format!("={}1{}", "(".repeat(8), ")".repeat(8)), "1");
    assert_eq!(
        calculate(&format!("={}1{}", "(".repeat(9), ")".repeat(9))),
        Calculation::Invalid,
    );
}
