//! More to do with numbers: rounding, angles, and what many of them say together.

use super::*;

pub(super) const NUMBERS: &[(&str, One)] = &[
    ("ACOS", |w, a| plain(w, a, f64::acos)),
    ("ASIN", |w, a| plain(w, a, f64::asin)),
    ("ATAN", |w, a| plain(w, a, f64::atan)),
    ("ATAN2", |w, a| {
        let (x, y) = (number(w, a, 0)?.value, number(w, a, 1)?.value);
        if x == 0.0 && y == 0.0 {
            return Err(Fault::Divide);
        }
        Ok(Value::number(y.atan2(x)))
    }),
    ("CEILING.MATH", |w, a| stepped_by_size(w, a, f64::ceil)),
    ("COMBIN", |w, a| {
        let (all, some) = (
            number(w, a, 0)?.value.trunc(),
            number(w, a, 1)?.value.trunc(),
        );
        if some < 0.0 || some > all {
            return Err(Fault::Number);
        }
        let some = some.min(all - some);
        // Whole after every step; what is far too many ends as a fault.
        let mut ways = 1.0f64;
        let mut one = 1.0;
        while one <= some && ways.is_finite() {
            ways = (ways * (all - some + one) / one).round();
            one += 1.0;
        }
        Ok(Value::number(ways))
    }),
    ("CORREL", |w, a| {
        let line = Line::through(w, a, 0)?;
        Ok(Value::number(line.xy / (line.xx * line.yy).sqrt()))
    }),
    ("COS", |w, a| plain(w, a, f64::cos)),
    ("DEGREES", |w, a| plain(w, a, f64::to_degrees)),
    ("EVEN", |w, a| {
        let n = number(w, a, 0)?;
        Ok(Value::like(
            (n.value.abs() / 2.0).ceil() * 2.0 * sign(n.value),
            n.look,
        ))
    }),
    ("EXP", |w, a| plain(w, a, f64::exp)),
    ("FACT", |w, a| {
        let n = number(w, a, 0)?.value.trunc();
        if !(0.0..=170.0).contains(&n) {
            return Err(Fault::Number);
        }
        Ok(Value::number((1..=n as u32).map(f64::from).product()))
    }),
    ("FLOOR.MATH", |w, a| stepped_by_size(w, a, f64::floor)),
    ("FORECAST", forecast),
    ("FORECAST.LINEAR", forecast),
    ("GCD", |w, a| {
        let all = wholes(w, a)?;
        Ok(Value::number(all.into_iter().fold(0.0, common)))
    }),
    ("GEOMEAN", |w, a| {
        let all = numbers(w, a)?;
        if all.is_empty() || all.iter().any(|n| n.value <= 0.0) {
            return Err(Fault::Number);
        }
        let logs: f64 = all.iter().map(|n| n.value.ln()).sum();
        Ok(Value::like((logs / all.len() as f64).exp(), look_of(&all)))
    }),
    ("INTERCEPT", |w, a| {
        let line = Line::through(w, a, 0)?;
        Ok(Value::number(line.y - line.slope()? * line.x))
    }),
    ("LCM", |w, a| {
        let mut least = 1.0;
        for n in wholes(w, a)? {
            least = match common(least, n) {
                0.0 => 0.0,
                common => least / common * n,
            };
            if least > MOST_WHOLE {
                return Err(Fault::Number);
            }
        }
        Ok(Value::number(least))
    }),
    ("MODE", most_often),
    ("MODE.SNGL", most_often),
    ("MROUND", |w, a| {
        let (n, step) = (number(w, a, 0)?, number(w, a, 1)?.value);
        if n.value * step < 0.0 {
            return Err(Fault::Number);
        }
        if step == 0.0 {
            return Ok(Value::like(0.0, n.look));
        }
        Ok(Value::like(number::round(n.value / step, 0) * step, n.look))
    }),
    ("ODD", |w, a| {
        let n = number(w, a, 0)?;
        let size = ((n.value.abs() - 1.0) / 2.0).ceil().max(0.0) * 2.0 + 1.0;
        Ok(Value::like(size * sign(n.value), n.look))
    }),
    ("PERCENTILE", |w, a| {
        percentile(w, a, number(w, a, 1)?.value)
    }),
    ("PERCENTILE.INC", |w, a| {
        percentile(w, a, number(w, a, 1)?.value)
    }),
    ("QUARTILE", |w, a| {
        percentile(w, a, number(w, a, 1)?.value.trunc() / 4.0)
    }),
    ("QUARTILE.INC", |w, a| {
        percentile(w, a, number(w, a, 1)?.value.trunc() / 4.0)
    }),
    ("QUOTIENT", |w, a| {
        let (n, by) = (number(w, a, 0)?.value, number(w, a, 1)?.value);
        if by == 0.0 {
            return Err(Fault::Divide);
        }
        Ok(Value::number((n / by).trunc()))
    }),
    ("RADIANS", |w, a| plain(w, a, f64::to_radians)),
    ("RANK", |w, a| {
        ranks(w, a).map(|(ahead, _)| whole(ahead + 1))
    }),
    ("RANK.AVG", |w, a| {
        let (ahead, same) = ranks(w, a)?;
        Ok(Value::number(ahead as f64 + (same + 1) as f64 / 2.0))
    }),
    ("RANK.EQ", |w, a| {
        ranks(w, a).map(|(ahead, _)| whole(ahead + 1))
    }),
    ("SIGN", |w, a| {
        let n = number(w, a, 0)?.value;
        Ok(Value::number(if n == 0.0 { 0.0 } else { n.signum() }))
    }),
    ("SIN", |w, a| plain(w, a, f64::sin)),
    ("SLOPE", |w, a| {
        Line::through(w, a, 0)?.slope().map(Value::number)
    }),
    ("STDEV", |w, a| deviation(w, a, true)),
    ("STDEV.P", |w, a| deviation(w, a, false)),
    ("STDEV.S", |w, a| deviation(w, a, true)),
    ("STDEVP", |w, a| deviation(w, a, false)),
    ("SUBTOTAL", |w, a| {
        let name = match number(w, a, 0)?.value.trunc() as i64 {
            1 | 101 => "AVERAGE",
            2 | 102 => "COUNT",
            3 | 103 => "COUNTA",
            4 | 104 => "MAX",
            5 | 105 => "MIN",
            6 | 106 => "PRODUCT",
            7 | 107 => "STDEV",
            8 | 108 => "STDEVP",
            9 | 109 => "SUM",
            10 | 110 => "VAR",
            11 | 111 => "VARP",
            _ => return Err(Fault::Value),
        };
        let mut values = Vec::new();
        for ix in 1..a.len() {
            let places = area(w, a, ix)?.places();
            // Other subtotals are parts of it already.
            let counted = places.filter(|place| !w.is_subtotal(*place));
            values.extend(counted.map(|place| w.cell(place).clone()));
        }
        if values.is_empty() {
            values.push(Value::Nothing);
        }
        let values = Spread {
            size: (values.len(), 1),
            values,
            in_table: true,
        };
        let function = Function::named(name).ok_or(Fault::Value)?;
        function.run(w, &[Expr::Many(values.into())])
    }),
    ("SUMSQ", |w, a| {
        let all = numbers(w, a)?;
        Ok(Value::number(all.iter().map(|n| n.value * n.value).sum()))
    }),
    ("TAN", |w, a| plain(w, a, f64::tan)),
    ("TRUNC", |w, a| rounded(w, a, |value| steady(value).trunc())),
    ("VAR", |w, a| {
        variance(&numbers(w, a)?, true).map(Value::number)
    }),
    ("VAR.P", |w, a| {
        variance(&numbers(w, a)?, false).map(Value::number)
    }),
    ("VAR.S", |w, a| {
        variance(&numbers(w, a)?, true).map(Value::number)
    }),
    ("VARP", |w, a| {
        variance(&numbers(w, a)?, false).map(Value::number)
    }),
];

fn plain(work: &Work, arguments: &[Expr], change: fn(f64) -> f64) -> Answer {
    Ok(Value::number(change(number(work, arguments, 0)?.value)))
}

/// 1 or -1; 0 counts as above nothing.
fn sign(value: f64) -> f64 {
    if value < 0.0 { -1.0 } else { 1.0 }
}

/// To the next multiple of a step up or down, or away from 0 and towards it when a third argument
/// says so.
fn stepped_by_size(work: &Work, arguments: &[Expr], round: fn(f64) -> f64) -> Answer {
    let n = number(work, arguments, 0)?;
    let step = optional(work, arguments, 1, 1.0)?.abs();
    if step == 0.0 {
        return Ok(Value::like(0.0, n.look));
    }
    let by_size = n.value < 0.0 && optional(work, arguments, 2, 0.0)? != 0.0;
    let step = if by_size { -step } else { step };
    Ok(Value::like(round(steady(n.value / step)) * step, n.look))
}

/// Past it some whole numbers are missing, and what divides them cannot be told.
const MOST_WHOLE: f64 = 9_007_199_254_740_992.0;

/// The numbers without their decimals, none of them below nothing.
fn wholes(work: &Work, arguments: &[Expr]) -> Result<Vec<f64>, Fault> {
    let all: Vec<_> = numbers(work, arguments)?
        .iter()
        .map(|n| n.value.trunc())
        .collect();
    if all.iter().any(|n| !(0.0..=MOST_WHOLE).contains(n)) {
        return Err(Fault::Number);
    }
    Ok(all)
}

/// The largest number that divides both.
fn common(mut a: f64, mut b: f64) -> f64 {
    while b != 0.0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The number of `arguments` that is there most often, the first of them.
fn most_often(work: &Work, arguments: &[Expr]) -> Answer {
    let all = numbers(work, arguments)?;
    let mut times = std::collections::HashMap::new();
    for n in &all {
        *times.entry(n.value.to_bits()).or_insert(0) += 1;
    }
    let most = times.values().copied().max().filter(|most| *most > 1);
    let most = most.ok_or(Fault::Missing)?;
    let first = all.into_iter().find(|n| times[&n.value.to_bits()] == most);
    first.map(Value::Number).ok_or(Fault::Missing)
}

/// The number of the first argument with `part` of them all below it, between two of them where it
/// falls there.
fn percentile(work: &Work, arguments: &[Expr], part: f64) -> Answer {
    let mut all = numbers(work, &arguments[..1])?;
    if all.is_empty() || !(0.0..=1.0).contains(&part) {
        return Err(Fault::Number);
    }
    all.sort_by(|a, b| a.value.total_cmp(&b.value));
    let at = steady(part * (all.len() - 1) as f64);
    let (low, high) = (
        all[at.floor() as usize].value,
        all[at.ceil() as usize].value,
    );
    Ok(Value::like(low + (high - low) * at.fract(), look_of(&all)))
}

/// How many numbers come before the wanted one, and how many are the same.
fn ranks(work: &Work, arguments: &[Expr]) -> Result<(usize, usize), Fault> {
    let wanted = number(work, arguments, 0)?.value;
    let all = numbers(work, &arguments[1..arguments.len().min(2)])?;
    let upwards = optional(work, arguments, 2, 0.0)? != 0.0;
    let same = all.iter().filter(|n| n.value == wanted).count();
    if same == 0 {
        return Err(Fault::Missing);
    }
    let is_ahead = |n: &&Number| match upwards {
        true => n.value < wanted,
        false => n.value > wanted,
    };
    Ok((all.iter().filter(is_ahead).count(), same))
}

/// How far numbers lie from their average, squared. Of a `sample` it says more about all others.
fn variance(all: &[Number], sample: bool) -> Result<f64, Fault> {
    let count = all.len().checked_sub(usize::from(sample));
    let count = count.filter(|count| *count > 0).ok_or(Fault::Divide)?;
    let average = all.iter().map(|n| n.value).sum::<f64>() / all.len() as f64;
    let far = all.iter().map(|n| (n.value - average).powi(2));
    Ok(far.sum::<f64>() / count as f64)
}

fn deviation(work: &Work, arguments: &[Expr], sample: bool) -> Answer {
    let all = numbers(work, arguments)?;
    Ok(Value::like(variance(&all, sample)?.sqrt(), look_of(&all)))
}

/// The straight line nearest to some points.
struct Line {
    /// The averages.
    x: f64,
    y: f64,
    /// How far the points lie from them, times each other.
    xx: f64,
    yy: f64,
    xy: f64,
}

impl Line {
    /// The argument at `ix` says how high each point is, and the next one how far along. Pairs
    /// without two numbers are passed over.
    fn through(work: &Work, arguments: &[Expr], ix: usize) -> Result<Self, Fault> {
        let (ys, xs) = (work.grid(arguments, ix)?, work.grid(arguments, ix + 1)?);
        let count = |grid: &Grid| grid.size().0 * grid.size().1;
        if count(&ys) != count(&xs) {
            return Err(Fault::Missing);
        }
        let mut points = Vec::new();
        for pair in xs.values(work).zip(ys.values(work)) {
            match pair {
                (Value::Fault(fault), _) | (_, Value::Fault(fault)) => return Err(*fault),
                (Value::Number(x), Value::Number(y)) => points.push((x.value, y.value)),
                _ => {}
            }
        }
        if points.is_empty() {
            return Err(Fault::Divide);
        }
        let average =
            |of: fn(&(f64, f64)) -> f64| points.iter().map(of).sum::<f64>() / points.len() as f64;
        let (x, y) = (average(|point| point.0), average(|point| point.1));
        let sum = |of: &dyn Fn(&(f64, f64)) -> f64| points.iter().map(of).sum();
        Ok(Self {
            x,
            y,
            xx: sum(&|point| (point.0 - x).powi(2)),
            yy: sum(&|point| (point.1 - y).powi(2)),
            xy: sum(&|point| (point.0 - x) * (point.1 - y)),
        })
    }

    fn slope(&self) -> Result<f64, Fault> {
        if self.xx == 0.0 {
            return Err(Fault::Divide);
        }
        Ok(self.xy / self.xx)
    }
}

fn forecast(work: &Work, arguments: &[Expr]) -> Answer {
    let at = number(work, arguments, 0)?.value;
    let line = Line::through(work, arguments, 1)?;
    Ok(Value::number(line.y + line.slope()? * (at - line.x)))
}
