# std.numeric.ode

Initial value problems for ordinary differential equations: solve $y' = f(t, y)$
from one time to another, with a fixed step or a step chosen from an error
estimate.

```kestrel
import numeric.ode
import std.math

let decay := ode.solve((t, y) => -y, 1.0, 0.0, 2.0)?
print(decay.finalValue())    // 0.13533528325935734
print(math.exp(-2.0))        // 0.1353352832366127
```

Every solver returns a solution or one of the four `OdeError` cases. A solver
never returns `NaN` or a value it could not check.

## Errors

| Case | When |
|---|---|
| `BadRange(msg)` | `to` is not greater than `from`, a bound or the step is not finite, the step is not positive, the tolerance is not positive, `maxSteps` is below one, `y0` has the wrong shape, or the step is too small to move the clock. |
| `NotFinite(msg)` | A starting value, a derivative or a computed value was not finite. The message names the time where it appeared. |
| `TooManySteps(budget)` | The step budget ran out, or the adaptive step shrank below the spacing of doubles. |
| `Outside(msg)` | A time passed to `at` is not in the solved range. |

```kestrel
import numeric.ode

print(match ode.solve((t, y) => -y, 1.0, 2.0, 1.0) { BadRange(msg) => msg, _ => "no error" })
// to must be greater than from
print(match ode.solve((t, y) => -y, 0.0 / 0.0, 0.0, 2.0) { NotFinite(msg) => msg, _ => "no error" })
// y0 is not finite at t = 0.0
```

An enum that extends `Error` can be returned where `Error` is expected, so the
cases are matched by their bare names.

## Solving one equation

### `solve(f, y0, from, to, step = 0.01) : Solution or Error`

Classic fourth-order Runge-Kutta with a fixed step. The error of one step is
$O(h^{5})$ and of the whole solve $O(h^{4})$, so halving the step cuts the error
by about sixteen.

| Argument | Meaning |
|---|---|
| `f : (double, double) -> double` | The right-hand side $f(t, y)$. It must be free of effects. |
| `y0 : double` | The value at `from`. |
| `from : double` | The first time. |
| `to : double` | The last time; it must be greater than `from`. |
| `step : double` | The largest step. |

```kestrel
import numeric.ode
import std.math

let decay := ode.solve((t, y) => -y, 1.0, 0.0, 2.0)?
print(decay.steps())                              // 200
print((decay.finalValue() - math.exp(-2.0)).abs())   // 2.2744639505134501e-11
```

Neighbouring grid points are at most `step` apart, and the last step is
shortened so the grid ends exactly at `to`. A request that would need more than
a million steps returns `TooManySteps`.

### `solveAdaptive(f, y0, from, to, tolerance = 1.0e-6, initialStep = 0.01, maxSteps = 100000) : Solution or Error`

Dormand-Prince 5(4): a fifth-order formula and an embedded fourth-order one,
whose difference estimates the error of the step. An attempt is accepted when
that estimate is at most `tolerance` times $(1 + |y|)$ at the start of the step.
An accepted step proposes a larger next one; a rejected step is thrown away and
retried smaller. Only accepted points are recorded.

| Argument | Meaning |
|---|---|
| `f : (double, double) -> double` | The right-hand side $f(t, y)$. |
| `y0 : double` | The value at `from`. |
| `from : double` | The first time. |
| `to : double` | The last time; it must be greater than `from`. |
| `tolerance : double` | The largest estimated local error for an accepted step. |
| `initialStep : double` | The size of the first attempt; the controller moves it at once. |
| `maxSteps : Int` | The most steps the solver will attempt, accepted or rejected. |

```kestrel
import numeric.ode
import std.math

let loose := ode.solveAdaptive((t, y) => y, 1.0, 0.0, 2.0, tolerance = 1.0e-4)?
let tight := ode.solveAdaptive((t, y) => y, 1.0, 0.0, 2.0, tolerance = 1.0e-9)?
print(loose.steps())                                  // 6
print(tight.steps())                                  // 33
print((loose.finalValue() - math.exp(2.0)).abs())     // 0.00010722611179048158
print((tight.finalValue() - math.exp(2.0)).abs())     // 3.8899079513043944e-09
```

The promise is on each step, not on the whole solve. A smaller tolerance gives a
smaller error and more steps; on a smooth problem the error at the recorded
points stays within a few times the tolerance, and a fast decay such as
$y' = -50y$ stays inside it too. Because the tolerance is absolute, a solution
that decays toward zero can wander by about the tolerance near zero.

Dormand-Prince is explicit, so it is not a method for stiff problems. When a
fast mode forces the step down to the stability limit, the run ends in
`TooManySteps` instead of returning a wrong answer. There is no implicit solver
here.

## Systems

### `system(f, y0, from, to, step = 0.01) : SystemSolution or Error`

The same fixed-step Runge-Kutta method, component by component, for a state
vector. The right-hand side returns one derivative per component; a list of the
wrong length is `BadRange`, and a non-finite component is `NotFinite`.

| Argument | Meaning |
|---|---|
| `f : (double, List[double]) -> List[double]` | The right-hand side $y' = f(t, y)$. |
| `y0 : List[double]` | The state at `from`, with at least one component. |
| `from : double` | The first time. |
| `to : double` | The last time; it must be greater than `from`. |
| `step : double` | The largest step. |

A second-order equation becomes a system of two first-order equations. For
$x'' = -x$, take the state $(x, x')$:

```kestrel
import numeric.ode
import std.math

let oscillator := ode.system((t, y) => [y.at(1), -y.at(0)], [1.0, 0.0], 0.0, 10.0, step = 0.01)?
let state := oscillator.at(3.0)?
print(state)                             // [-0.98999249656310562, -0.14112000830706331]
print(math.cos(3.0))                     // -0.98999249660044542
print(-math.sin(3.0))                    // -0.14112000805986721
```

The list `[x, x']` starts at `[1.0, 0.0]`, so $x = \cos t$ and $x' = -\sin t$.

## Reading the result

A `Solution` holds the scalar trajectory and a `SystemSolution` holds the vector
one. Both record the starting point and every accepted point after it.

| Method | Meaning |
|---|---|
| `times() : List[double]` | The time of every recorded point, in order. |
| `values() : List[double]` | The value at every recorded point (`List[List[double]]` for a system). |
| `steps() : Int` | How many steps separate the last point from the first. |
| `finalValue() : double` | The value at the last point (`List[double]` for a system). |
| `at(t) : double or Error` | The value at `t`, between recorded points (`List[double] or Error` for a system). |

`finalValue()` is not named `final()` because `final` is a reserved word in
Kestrel.

`at` interpolates linearly between the two recorded points around `t`, so it is
second order even when the recorded values are fourth or fifth order. On a fine
fixed grid the difference is small; on an adaptive grid with large steps it can
be much larger than the tolerance. A time before the first point or after the
last is `Outside`:

```kestrel
import numeric.ode
import std.math

let decay := ode.solve((t, y) => -y, 1.0, 0.0, 2.0)?
print(decay.at(0.5)?)                                         // 0.60653065973811693
print(math.exp(-0.5))                                         // 0.60653065971263342
print(match decay.at(2.5) { Outside(msg) => msg, _ => "inside" })
// t = 2.5 is outside the solved range [0.0, 2.0]
```

## Stopping at an event

### `until(f, y0, from, to, step, event) : Solution or Error`

The fixed-step solver stops at the first step whose end point satisfies `event`.
The event is tested once per step, after the step, and the initial point is not
tested. This is step-granular: it is not a root finder, and the stop time is the
end of the step that first satisfies the condition, not the time where the
condition becomes true. When no step satisfies the event, the result covers the
whole interval.

| Argument | Meaning |
|---|---|
| `f : (double, double) -> double` | The right-hand side $f(t, y)$. |
| `y0 : double` | The value at `from`. |
| `from : double` | The first time. |
| `to : double` | The last time; it must be greater than `from`. |
| `step : double` | The step. |
| `event : (double, double) -> Bool` | The test, over the time and the value. |

For $y' = -y$ with $y(0) = 1$, the value reaches $0.5$ at $t = \ln 2 \approx
0.6931$. With a step of $0.05$ the solver stops at $0.7$, the first step end
below $0.5$:

```kestrel
import numeric.ode

let stopped := ode.until((t, y) => -y, 1.0, 0.0, 1.0, 0.05, (t, y) => y <= 0.5)?
print(stopped.steps())                                     // 14
print(stopped.finalValue())                                // 0.49658532266684702
print(stopped.times().at(stopped.steps()))                 // 0.70000000000000007
```

A finer step lands closer to $\ln 2$; the condition is only as precise as the
grid.

## Plotting a solution

The times and values are plain lists, so they go straight into a figure:

```kestrel
import numeric.ode
import std.kesplot
import std.math

let decay := ode.solve((t, y) => -y, 1.0, 0.0, 2.0)?
let figure := Figure()
figure.plot(decay.times(), decay.values(), label = "Runge-Kutta")
figure.plot(decay.times(), [math.exp(-t) for t in decay.times()], label = "exact")
figure.xLabel("t")
figure.yLabel("y")
figure.legend()
figure.save("decay.svg")?
```

## Notes

- `f` is called only with the current time and value; the solver keeps no state
  of its own and two calls on the same arguments agree.
- The solver does not check a Lipschitz condition or stiffness. The error
  estimate is the only guide it has.
- A `Solution` is immutable. Every call returns a value or an `OdeError`; there
  is nothing to reset between runs.
