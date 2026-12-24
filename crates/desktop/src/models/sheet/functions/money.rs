//! Loans, savings and what an investment brings.

use super::*;

pub(super) const MONEY: &[(&str, One)] = &[
    ("FV", |w, a| {
        let loan = Loan::read(w, a, [Some(0), Some(1), Some(2), Some(3), None, Some(4)])?;
        Ok(Value::like(loan.after(loan.times), loan.look))
    }),
    ("IPMT", |w, a| {
        let (loan, interest) = one_payment(w, a)?;
        Ok(Value::like(interest, loan.look))
    }),
    ("IRR", |w, a| {
        let flows = numbers(w, &a[..a.len().min(1)])?;
        let flows: Vec<_> = flows.iter().map(|n| n.value).collect();
        if !(flows.iter().any(|n| *n > 0.0) && flows.iter().any(|n| *n < 0.0)) {
            return Err(Fault::Number);
        }
        let worth = |rate: f64| {
            flows
                .iter()
                .rev()
                .fold(0.0, |sum, n| sum / (1.0 + rate) + n)
        };
        rate(w, flows.len(), worth, optional(w, a, 1, 0.1)?)
    }),
    ("NPER", |w, a| {
        let loan = Loan::read(w, a, [Some(0), None, Some(1), Some(2), Some(3), Some(4)])?;
        Ok(Value::number(if loan.rate == 0.0 {
            -(loan.now + loan.later) / loan.each
        } else {
            let each = loan.each * loan.due() / loan.rate;
            ((each - loan.later) / (each + loan.now)).ln() / loan.rate.ln_1p()
        }))
    }),
    ("NPV", |w, a| {
        let rate = number(w, a, 0)?.value;
        let flows = numbers(w, &a[a.len().min(1)..])?;
        let worth = flows
            .iter()
            .rev()
            .fold(0.0, |sum, n| (sum + n.value) / (1.0 + rate));
        Ok(Value::like(worth, look_of(&flows)))
    }),
    ("PMT", |w, a| {
        let loan = Loan::read(w, a, [Some(0), Some(1), None, Some(2), Some(3), Some(4)])?;
        Ok(Value::like(loan.payment()?, loan.look))
    }),
    ("PPMT", |w, a| {
        let (loan, interest) = one_payment(w, a)?;
        Ok(Value::like(loan.each - interest, loan.look))
    }),
    ("PV", |w, a| {
        let loan = Loan::read(w, a, [Some(0), Some(1), Some(2), None, Some(3), Some(4)])?;
        let paid = loan.each * loan.payments(loan.times);
        Ok(Value::like(
            -(loan.later + paid) / loan.grown(loan.times),
            loan.look,
        ))
    }),
    ("RATE", |w, a| {
        let loan = Loan::read(w, a, [None, Some(0), Some(1), Some(2), Some(3), Some(4)])?;
        let left = |rate: f64| {
            let loan = Loan {
                rate,
                look: Look::default(),
                ..loan
            };
            loan.after(loan.times) - loan.later
        };
        rate(w, 4, left, optional(w, a, 5, 0.1)?)
    }),
    ("SLN", |w, a| {
        let (cost, left) = (number(w, a, 0)?, number(w, a, 1)?);
        let years = number(w, a, 2)?.value;
        if years == 0.0 {
            return Err(Fault::Divide);
        }
        let look = cost.look.beside(&left.look);
        Ok(Value::like((cost.value - left.value) / years, look))
    }),
];

/// Money lent or saved at some interest, with the same payment each time. What comes in is above
/// nothing and what goes out below it, as in every spreadsheet.
struct Loan {
    /// The interest from one payment to the next.
    rate: f64,
    times: f64,
    each: f64,
    now: f64,
    /// What is left after the last payment.
    later: f64,
    /// Paid at the start of the time it is for.
    early: bool,
    look: Look,
}

impl Loan {
    /// From the arguments: which of them is the rate, the times, each payment, what there is now
    /// and later, and whether it is paid early. What is not given is nothing.
    fn read(work: &Work, arguments: &[Expr], at: [Option<usize>; 6]) -> Result<Self, Fault> {
        let mut look = Look::default();
        let mut part = |ix: Option<usize>, is_money: bool| {
            let given = ix.filter(|ix| *ix < arguments.len());
            let Some(ix) = given else {
                return Ok(0.0);
            };
            let number = number(work, arguments, ix)?;
            if is_money {
                look = look.beside(&number.look);
            }
            Ok::<_, Fault>(number.value)
        };
        let [rate, times, each, now, later, early] = at;
        Ok(Self {
            rate: part(rate, false)?,
            times: part(times, false)?,
            each: part(each, true)?,
            now: part(now, true)?,
            later: part(later, true)?,
            early: part(early, false)? != 0.0,
            look,
        })
    }

    /// What 1 becomes over so many times.
    fn grown(&self, times: f64) -> f64 {
        (times * self.rate.ln_1p()).exp()
    }

    /// What a payment is worth more because it is paid early.
    fn due(&self) -> f64 {
        if self.early { 1.0 + self.rate } else { 1.0 }
    }

    /// What so many payments of 1 become.
    fn payments(&self, times: f64) -> f64 {
        if self.rate == 0.0 {
            return times;
        }
        (times * self.rate.ln_1p()).exp_m1() / self.rate * self.due()
    }

    /// What is there after so many payments.
    fn after(&self, times: f64) -> f64 {
        -(self.now * self.grown(times) + self.each * self.payments(times))
    }

    /// What each payment has to be.
    fn payment(&self) -> Result<f64, Fault> {
        if self.times == 0.0 {
            return Err(Fault::Number);
        }
        Ok(-(self.now * self.grown(self.times) + self.later) / self.payments(self.times))
    }
}

/// A loan paid back evenly, and the interest in one of its payments.
fn one_payment(work: &Work, arguments: &[Expr]) -> Result<(Loan, f64), Fault> {
    let at = [Some(0), Some(2), None, Some(3), Some(4), Some(5)];
    let mut loan = Loan::read(work, arguments, at)?;
    loan.each = loan.payment()?;
    let which = number(work, arguments, 1)?.value;
    if which < 1.0 || which >= loan.times + 1.0 {
        return Err(Fault::Number);
    }
    let interest = match loan.early {
        true if which == 1.0 => 0.0,
        _ => loan.after(which - 1.0) * loan.rate / loan.due(),
    };
    Ok((loan, interest))
}

/// The rate for which nothing is left, the nearest to `guess`. Each try takes as long as looking at
/// so many cells.
fn rate(work: &Work, cells: usize, left: impl Fn(f64) -> f64, guess: f64) -> Answer {
    const STEPS: i32 = 480;
    if work.has_read(cells * STEPS as usize) {
        return Err(Fault::Number);
    }
    // From -99% to 100,000%, in steps that grow with it.
    let at = |step: i32| 0.01 * 1e5f64.powf(f64::from(step) / f64::from(STEPS)) - 1.0;
    let mut found: Option<(f64, f64)> = None;
    let mut before = left(at(0));
    for step in 1..=STEPS {
        let now = left(at(step));
        let is_between = (before >= 0.0) != (now >= 0.0);
        if is_between && before.is_finite() && now.is_finite() {
            let far = |(low, high): (f64, f64)| ((low + high) / 2.0 - guess).abs();
            let between = (at(step - 1), at(step));
            if found.is_none_or(|other| far(between) < far(other)) {
                found = Some(between);
            }
        }
        before = now;
    }
    let (mut low, mut high) = found.ok_or(Fault::Number)?;
    let is_past = left(low) >= 0.0;
    for _ in 0..100 {
        let middle = (low + high) / 2.0;
        if (left(middle) >= 0.0) == is_past {
            low = middle;
        } else {
            high = middle;
        }
    }
    let look = Look {
        kind: Kind::Percent,
        ..Look::default()
    };
    // What halving leaves is not part of it.
    Ok(Value::like(number::round((low + high) / 2.0, 14), look))
}
