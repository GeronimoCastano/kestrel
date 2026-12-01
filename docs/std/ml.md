# std.ml

Classical machine learning: preprocessing, regression, classification, trees
and ensembles, calibration, conformal prediction, Bayesian inference, clustering,
decomposition, splitting and metrics.

```kestrel
import std.ml.{LinearRegression, StandardScaler, meanSquaredError}

let x := Tensor([1.0, 2.0, 2.0, 1.0, 4.0, 3.0, 5.0, 6.0], shape = (4, 2))
let y := Tensor([9.0, 8.0, 18.0, 29.0], shape = (4,))

let scaler := StandardScaler.fit(x)
print(scaler.means)
print(scaler.scales)

let model := LinearRegression.fit(x, y)
print(model.coefficients)
print(model.intercept)
print(meanSquaredError(y, model.predict(x)))
```

The shape of the API is the same everywhere: a static `fit` returns a *fitted*
value, and the fitted value answers `predict` or `transform`. The training data
is not kept.

This is the guide. The [reference](ml-api.md) lists every member of `std.ml` with its signature and arguments.

## Preprocessing

| Class | Fitted value | Methods and fields |
|---|---|---|
| `StandardScaler` | `FittedStandardScaler` | `transform`, `means`, `scales` |
| `MinMaxScaler` | `FittedMinMaxScaler` | `transform`, the recorded minimum and maximum |
| `PolynomialFeatures` | `FittedPolynomialFeatures` | `transform`, the degree used |

`StandardScaler.fit(x)`, `MinMaxScaler.fit(x)` and
`PolynomialFeatures.fit(x, degree)` all return the fitted transformer.
`MinMaxScaler.fitTransform(x)` and `PolynomialFeatures.fitTransform(x, degree)`
skip the intermediate value.

## Regression

| Class | Fitted value | Methods and fields |
|---|---|---|
| `LinearRegression` | `FittedLinearRegression` | `predict`, `coefficients`, `intercept` |
| `LogisticRegression` | `FittedLogisticRegression` | `predict`, the learned weights |

```kestrel
let model := LinearRegression.fit(x, y)
let guess := model.predict(x)
```

`LogisticRegression.fit(x, labels, threshold = 0.5, iterations = 1000)` trains a
binary classifier by gradient descent.

## Classification

| Class | Fitted value | Methods |
|---|---|---|
| `KNeighborsClassifier` | `FittedKNeighborsClassifier` | `predict` |

```kestrel
let neighbors := KNeighborsClassifier.fit(x, labels, 3)
print(neighbors.predict(x))
```

## Trees and ensembles

| Class | Fitted value | Methods |
|---|---|---|
| `DecisionTreeClassifier` | `FittedDecisionTreeClassifier` | `predict`, `predictProba`, `importance` |
| `RandomForestClassifier` | `FittedRandomForestClassifier` | `predict`, `predictProba`, `accuracy`, `importance` |
| `RandomForestRegressor` | `FittedRandomForestRegressor` | `predict`, `r2Score`, `importance` |

A tree splits one feature at a time, at the midpoint between two neighbouring
values, and keeps the split that lowers the impurity most: Gini impurity for a
classifier and variance for a regressor. `maxDepth` stops the growth and
`minSamples` is the smallest number of rows a split may leave on either side.
The split search shuffles the feature order first, so `fit` needs an `rng` and
two seeds may break a tie between equally good splits differently.

```kestrel
import std.ml.{RandomForestClassifier}
import std.random.{Rng}

let points := Tensor([0.0, 0.0, 0.2, 0.1, 0.1, 0.3, 3.0, 3.1, 3.2, 2.9, 3.1, 3.0], shape = (6, 2))
let labels := Tensor([0.0, 0.0, 0.0, 1.0, 1.0, 1.0])
let rng := Rng.seeded(7)
let forest := RandomForestClassifier.fit(
    points,
    labels,
    trees = 25,
    maxDepth = 4,
    minSamples = 1,
    features = 0,
    rng = rng,
)
print(forest.accuracy(points, labels))     // 1.0
print(forest.importance())                 // two numbers that sum to 1.0
```

A forest bootstraps the rows and draws a random subset of the features at every
split; `features = 0` uses the square root of the feature count, rounded down to
at least one. The same seed gives the same trees and the same importances, so a
result can be reproduced.

`predict` returns the majority vote of the trees. `predictProba` averages the
leaf probabilities of the positive class, the last label in sorted order, which
is `1.0` for labels `0.0` and `1.0`. `importance` is the mean impurity decrease
of each feature, scaled to sum to one.

## Calibration and conformal prediction

| Function | Meaning |
|---|---|
| `calibrationCurve(probabilities, labels, bins)` | Bins the predicted probabilities and records the observed frequency in each bin. |
| `conformalQuantile(residuals, alpha)` | The conformal quantile of absolute residuals, with the finite-sample correction. |
| `conformalInterval(prediction, halfWidth)` | The two ends of one interval. |
| `conformalCoverage(lower, upper, actual)` | The fraction of actual values inside their intervals. |
| `conformalScore(probability)` | One minus the probability of a label. |
| `conformalThreshold(scores, alpha)` | The score threshold a target coverage needs. |
| `conformalSet(probabilities, threshold)` | The label positions whose score is at most the threshold. |
| `conformalRegressor(predictor, calibrationX, calibrationY, alpha)` | Wraps a point predictor with a calibrated interval. |

`calibrationCurve` returns a `CalibrationCurve` with `fractions()`, `means()`,
`counts()` and `expectedCalibrationError()`. A calibrated predictor has an error
near zero; one that always says `0.9` while half the labels are positive has a
large one.

```kestrel
import std.ml.{calibrationCurve, conformalQuantile}

// A predictor that says 0.9 while half of the labels are positive.
let probabilities := Tensor([0.9, 0.9, 0.9, 0.9])
let labels := Tensor([1.0, 0.0, 1.0, 0.0])
let curve := calibrationCurve(probabilities, labels, 10)
print(curve.expectedCalibrationError())     // 0.4

// Five calibration residuals and a target coverage of 0.8.
let residuals := Tensor([0.1, 0.4, 0.2, 0.5, 0.3])
print(conformalQuantile(residuals, 0.2))    // 0.5
```

`conformalQuantile` asks for the $\lceil (n+1)(1-\alpha) \rceil$-th smallest
residual, so a finite calibration set still gives the promised coverage. When
that rank is past the end of the sample it returns infinity: the calibration set
is too small to promise anything.

`calibrationCurve` and the conformal functions take rows in the same order, and a
row whose interval covers its actual value counts once in `conformalCoverage`.
`ConformalRegressor` holds the predictor and one width, and its `interval(X)`
answers both ends as tensors. Given a fitted model and calibration rows it never
saw:

```kestrel
import std.ml.{conformalCoverage, conformalRegressor}

let calibrated := conformalRegressor(
    move (T : DynTensor[double]) => model.predict(T),
    calibrationX,
    calibrationY,
    0.1,
)
let (lower, upper) := calibrated.interval(testX)
print(calibrated.halfWidth())
print(conformalCoverage(lower, upper, testY))
```

The lambda moves the model into the interval, because a stored function value
owns what it captured.

## Bayesian inference

`metropolis(target, start, steps, burnIn, proposalScale, rng)` runs a
Metropolis-Hastings chain with symmetric Gaussian proposals and returns a
`Chains`.

| Member | Meaning |
|---|---|
| `length()` | Kept steps, the ones after the burn-in. |
| `dimension()` | Number of parameters. |
| `trace(parameter)` | One column of the chain. |
| `mean()` | The mean of each parameter. |
| `sd()` | The sample standard deviation of each parameter. |
| `quantile(parameter, q)` | A quantile of one parameter, with linear interpolation. |
| `acceptance()` | Accepted proposals over all proposals, burn-in included. |
| `summary()` | One readable line per parameter, then the acceptance line. |

The target is an unnormalised log density: only ratios of its values matter, so
adding a constant to the whole target changes nothing. A proposal that lands
where the target is not finite is rejected. `proposalScale` sets the width of
the Gaussian proposal and must be positive; a small scale accepts nearly every
step and explores slowly, a large one rejects most steps.

```kestrel
import std.ml.{metropolis}
import std.random.{Rng}

function logNormal(theta : List[double]) : double {
    let value := theta.at(0)
    return -0.5 * value * value
}

let rng := Rng.seeded(31)
let chain := metropolis(logNormal, [0.0], 6000, 1000, 1.0, rng)
print(chain.mean())        // near 0.0
print(chain.sd())          // near 1.0
print(chain.acceptance())  // 0.2 to 0.8 for a well-sized proposal
print(chain.summary())
```

The same seed and the same start give exactly the same chain, so a run can be
repeated.

## Clustering and decomposition

| Class | Fitted value | Methods and fields |
|---|---|---|
| `KMeans` | `FittedKMeans` | `fit(x, k, iterations)`, `predict` |
| `PCA` | `FittedPCA` | `fit(x, components)`, `transform`, `explainedVariance` |

```kestrel
let pca := PCA.fit(x, 1)
print(pca.transform(x).shape())
print(pca.explainedVariance)
```

## Splitting

| Function | Meaning |
|---|---|
| `trainTestSplit(x, y, testCount, rng)` | Shuffles and cuts off a test set. |
| `foldIndices(n, folds, index)` | The train and test indices of one cross-validation fold. |

```kestrel
import std.random.{Rng}

let rng := Rng.seeded(7)
let (trainingX, testingX, trainingY, testingY) := trainTestSplit(x, y, 1, rng)
```

## Metrics

| Function | Meaning |
|---|---|
| `meanSquaredError(actual, predicted)` | Mean squared error. |
| `accuracy(actual, predicted)` | Fraction of equal labels. |
| `precision(actual, predicted)` | True positives over predicted positives. |
| `recall(actual, predicted)` | True positives over actual positives. |
| `f1Score(actual, predicted)` | The harmonic mean of precision and recall. |
| `confusionMatrix(actual, predicted)` | Four counts: true negatives, false positives, false negatives, true positives. |

```kestrel
let actual := Tensor([0.0, 0.0, 1.0, 1.0])
let predicted := Tensor([0.0, 1.0, 1.0, 0.0])
print(confusionMatrix(actual, predicted))
print(f1Score(actual, predicted))
```


The complete member list, with every signature and argument, is in the [std.ml reference](ml-api.md).

## Notes

- Labels are doubles, so a binary classification uses `0.0` and `1.0`.
- A feature matrix is rank 2 with one observation per row; a target vector is
  rank 1.
- The models are small and deterministic. For a neural network, use
  [`std.kesnet`](kesnet.md).
