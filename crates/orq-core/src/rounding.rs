pub fn round_to(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::round_to;

    #[test]
    fn rounds_half_to_even_on_decimal_boundary_cases() {
        let cases = [
            (2.675, 2, 2.67),
            (0.125, 2, 0.12),
            (0.375, 2, 0.38),
            (2.5, 0, 2.0),
            (3.5, 0, 4.0),
            (0.5, 0, 0.0),
            (1.25, 1, 1.2),
            (1.35, 1, 1.4),
            (0.05, 1, 0.1),
            (-0.05, 1, -0.1),
            (0.0, 2, 0.0),
            (1e-10, 3, 0.0),
            (123.456, 1, 123.5),
            (0.1 + 0.2, 3, 0.3),
            (1.0005, 3, 1.0),
            (1.5, 0, 2.0),
            (99.95, 1, 100.0),
            (100.0 - 33.35, 1, 66.7),
            (0.0425, 3, 0.043),
            (std::f64::consts::FRAC_1_SQRT_2, 3, 0.707),
            (8.645, 2, 8.64),
        ];
        for (value, digits, expected) in cases {
            assert_eq!(round_to(value, digits), expected, "{value} {digits}");
        }
    }

    #[test]
    fn keeps_negative_zero() {
        assert!(round_to(-0.5, 0).is_sign_negative());
        assert!(round_to(-0.04, 1).is_sign_negative());
    }

    #[test]
    fn passes_through_non_finite_values() {
        assert!(round_to(f64::NAN, 2).is_nan());
        assert_eq!(round_to(f64::INFINITY, 1), f64::INFINITY);
    }
}
