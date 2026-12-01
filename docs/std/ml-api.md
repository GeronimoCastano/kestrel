# std.ml reference

Part of [`std.ml`](ml.md); this page lists its members, the guide explains the workflow.

Every public member of `std.ml`. The path of each member is written from the
package root, as in `ml.LinearRegression.fit`; after `import std.ml` the
namespace is `ml`.

A model is fitted with a static `fit`, and the fitted value answers `predict` or
`transform`.

```kestrel
let scaler := StandardScaler.fit(x)
let model := LinearRegression.fit(scaler.transform(x), y)
let score := accuracy(y, model.predict(scaler.transform(x)))
```


### Types

- `ml.FittedStandardScaler`: A fitted standardiser: transform new data with its statistics.
- `ml.StandardScaler`: Standardises features to zero mean and unit variance.
- `ml.FittedLinearRegression`: A fitted linear model with coefficients and an intercept.
- `ml.LinearRegression`: Ordinary least squares.
- `ml.FittedMinMaxScaler`: A fitted range scaler.
- `ml.MinMaxScaler`: Scales features into a range.
- `ml.FittedPolynomialFeatures`: A fitted polynomial expansion.
- `ml.PolynomialFeatures`: Expands features into polynomial terms.
- `ml.FittedKNeighborsClassifier`: A fitted nearest-neighbour model.
- `ml.KNeighborsClassifier`: K-nearest-neighbours classification.
- `ml.FittedLogisticRegression`: A fitted logistic model.
- `ml.LogisticRegression`: Binary logistic regression by gradient descent.
- `ml.FittedKMeans`: A fitted k-means model.
- `ml.KMeans`: K-means clustering.
- `ml.FittedPCA`: A fitted projection with its explained variance.
- `ml.PCA`: Principal component analysis.
- `ml.FittedDecisionTreeClassifier`: A fitted decision tree.
- `ml.DecisionTreeClassifier`: A classification tree with binary splits.
- `ml.FittedRandomForestClassifier`: A fitted random forest of classification trees.
- `ml.RandomForestClassifier`: A random forest for classification.
- `ml.FittedRandomForestRegressor`: A fitted random forest of regression trees.
- `ml.RandomForestRegressor`: A random forest for regression.
- `ml.CalibrationCurve`: A reliability curve with its expected calibration error.
- `ml.ConformalRegressor`: A point predictor with a conformal interval.
- `ml.Chains`: The kept states of one Metropolis chain.

### FittedStandardScaler

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedStandardScaler.transform` | `FittedStandardScaler.transform(X : DynTensor[double]) : DynTensor[double]` | Transforms new data with the fitted parameters. |

### Functions

| Member | Signature | What it does |
|---|---|---|
| `ml.StandardScaler.fit` | `StandardScaler.fit(X : DynTensor[double]) : FittedStandardScaler` | Trains the model and returns a fitted value. |
| `ml.StandardScaler.fitTransform` | `StandardScaler.fitTransform(X : DynTensor[double]) : DynTensor[double]` | Fits on the data and transforms it in one step. |
| `ml.LinearRegression.fit` | `LinearRegression.fit(X : DynTensor[double], y : DynTensor[double], fitIntercept : Bool) : FittedLinearRegression` | Trains the model and returns a fitted value. |
| `ml.meanSquaredError` | `std.ml.meanSquaredError(actual : DynTensor[double], predicted : DynTensor[double]) : double` | The mean squared error. |
| `ml.meanAbsoluteError` | `std.ml.meanAbsoluteError(actual : DynTensor[double], predicted : DynTensor[double]) : double` | The mean absolute error. |
| `ml.r2Score` | `std.ml.r2Score(actual : DynTensor[double], predicted : DynTensor[double]) : double` | The coefficient of determination, $R^{2}$. |
| `ml.accuracy` | `std.ml.accuracy(actual : DynTensor[double], predicted : DynTensor[double]) : double` | The fraction of predictions that equal the labels. |
| `ml.MinMaxScaler.fit` | `MinMaxScaler.fit(X : DynTensor[double]) : FittedMinMaxScaler` | Trains the model and returns a fitted value. |
| `ml.MinMaxScaler.fitTransform` | `MinMaxScaler.fitTransform(X : DynTensor[double]) : DynTensor[double]` | Fits on the data and transforms it in one step. |
| `ml.PolynomialFeatures.fit` | `PolynomialFeatures.fit(X : DynTensor[double], bias : Bool) : FittedPolynomialFeatures` | Trains the model and returns a fitted value. |
| `ml.PolynomialFeatures.fitTransform` | `PolynomialFeatures.fitTransform(X : DynTensor[double], bias : Bool) : DynTensor[double]` | Fits on the data and transforms it in one step. |
| `ml.shuffleIndices` | `std.ml.shuffleIndices(count : Int, rng : Rng) : Array[Int]` | The positions in random order. |
| `ml.sliceIndices` | `std.ml.sliceIndices(indices : Array[Int], start : Int, stop : Int) : Array[Int]` | The values at a range of positions. |
| `ml.takeRows` | `std.ml.takeRows(X : DynTensor[double], indices : Array[Int]) : DynTensor[double]` | The rows at the given positions. |
| `ml.takeValues` | `std.ml.takeValues(y : DynTensor[double], indices : Array[Int]) : DynTensor[double]` | The values at the given positions. |
| `ml.trainTestSplit` | `std.ml.trainTestSplit(X : DynTensor[double], y : DynTensor[double], testCount : Int, rng : Rng) : (DynTensor[double], DynTensor[double], DynTensor[double], DynTensor[double])` | Splits a dataset into training and test parts. |
| `ml.KNeighborsClassifier.fit` | `KNeighborsClassifier.fit(X : DynTensor[double], y : DynTensor[double], neighbors : Int) : FittedKNeighborsClassifier` | Trains the model and returns a fitted value. |
| `ml.LogisticRegression.fit` | `LogisticRegression.fit(X : DynTensor[double], y : DynTensor[double], learningRate : double, iterations : Int, fitIntercept : Bool, solver : String) : FittedLogisticRegression` | Trains the model and returns a fitted value. |
| `ml.KMeans.fit` | `KMeans.fit(X : DynTensor[double], clusters : Int, iterations : Int) : FittedKMeans` | Trains the model and returns a fitted value. |
| `ml.PCA.fit` | `PCA.fit(X : DynTensor[double], nComponents : Int) : FittedPCA` | Trains the model and returns a fitted value. |
| `ml.DecisionTreeClassifier.fit` | `DecisionTreeClassifier.fit(X : DynTensor[double], y : DynTensor[double], maxDepth : Int, minSamples : Int, rng : Rng) : FittedDecisionTreeClassifier` | Trains a classification tree and returns a fitted value. |
| `ml.RandomForestClassifier.fit` | `RandomForestClassifier.fit(X : DynTensor[double], y : DynTensor[double], trees : Int, maxDepth : Int, minSamples : Int, features : Int, rng : Rng) : FittedRandomForestClassifier` | Trains a random forest and returns a fitted value. |
| `ml.RandomForestRegressor.fit` | `RandomForestRegressor.fit(X : DynTensor[double], y : DynTensor[double], trees : Int, maxDepth : Int, minSamples : Int, features : Int, rng : Rng) : FittedRandomForestRegressor` | Trains a random forest regressor and returns a fitted value. |
| `ml.calibrationCurve` | `std.ml.calibrationCurve(probabilities : DynTensor[double], labels : DynTensor[double], bins : Int) : CalibrationCurve` | Bins the predicted probabilities and records the observed frequency in each bin. |
| `ml.conformalQuantile` | `std.ml.conformalQuantile(residuals : DynTensor[double], alpha : double) : double` | The conformal quantile of absolute residuals, with the finite-sample correction. |
| `ml.conformalInterval` | `std.ml.conformalInterval(prediction : double, halfWidth : double) : (double, double)` | The two ends of one interval. |
| `ml.conformalCoverage` | `std.ml.conformalCoverage(lower : DynTensor[double], upper : DynTensor[double], actual : DynTensor[double]) : double` | The fraction of actual values inside their intervals. |
| `ml.conformalScore` | `std.ml.conformalScore(probability : double) : double` | One minus the probability of a label. |
| `ml.conformalThreshold` | `std.ml.conformalThreshold(scores : List[double], alpha : double) : double` | The score threshold a target coverage needs. |
| `ml.conformalSet` | `std.ml.conformalSet(probabilities : List[double], threshold : double) : List[Int]` | The label positions whose score is at most the threshold. |
| `ml.conformalRegressor` | `std.ml.conformalRegressor(predictor : (DynTensor[double]) -> DynTensor[double], calibrationX : DynTensor[double], calibrationY : DynTensor[double], alpha : double) : ConformalRegressor` | Wraps a point predictor with a calibrated interval. |
| `ml.metropolis` | `std.ml.metropolis(target : (List[double]) -> double, start : List[double], steps : Int, burnIn : Int, proposalScale : double, rng : Rng) : Chains` | Runs a Metropolis-Hastings chain over an unnormalised log density. |
| `ml.foldIndices` | `std.ml.foldIndices(count : Int, folds : Int, fold : Int) : (Array[Int], Array[Int])` | The train and test positions of one cross-validation fold. |
| `ml.confusionMatrix` | `std.ml.confusionMatrix(actual : DynTensor[double], predicted : DynTensor[double]) : (double, double, double, double)` | The four counts of a binary classifier. |
| `ml.precision` | `std.ml.precision(actual : DynTensor[double], predicted : DynTensor[double]) : double` | True positives over predicted positives. |
| `ml.recall` | `std.ml.recall(actual : DynTensor[double], predicted : DynTensor[double]) : double` | True positives over actual positives. |
| `ml.f1Score` | `std.ml.f1Score(actual : DynTensor[double], predicted : DynTensor[double]) : double` | The harmonic mean of precision and recall. |

### FittedLinearRegression

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedLinearRegression.predict` | `FittedLinearRegression.predict(X : DynTensor[double]) : DynTensor[double]` | Predicts for each row. |

### FittedMinMaxScaler

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedMinMaxScaler.transform` | `FittedMinMaxScaler.transform(X : DynTensor[double]) : DynTensor[double]` | Transforms new data with the fitted parameters. |

### FittedPolynomialFeatures

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedPolynomialFeatures.transform` | `FittedPolynomialFeatures.transform(X : DynTensor[double]) : DynTensor[double]` | Transforms new data with the fitted parameters. |

### FittedKNeighborsClassifier

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedKNeighborsClassifier.predict` | `FittedKNeighborsClassifier.predict(X : DynTensor[double]) : DynTensor[double]` | Predicts for each row. |

### FittedLogisticRegression

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedLogisticRegression.predictProba` | `FittedLogisticRegression.predictProba(X : DynTensor[double]) : DynTensor[double]` | The predicted probability for each row. |
| `ml.FittedLogisticRegression.predict` | `FittedLogisticRegression.predict(X : DynTensor[double]) : DynTensor[double]` | Predicts for each row. |

### FittedKMeans

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedKMeans.predict` | `FittedKMeans.predict(X : DynTensor[double]) : DynTensor[double]` | Predicts for each row. |

### FittedPCA

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedPCA.transform` | `FittedPCA.transform(X : DynTensor[double]) : DynTensor[double]` | Transforms new data with the fitted parameters. |

### FittedDecisionTreeClassifier

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedDecisionTreeClassifier.predict` | `FittedDecisionTreeClassifier.predict(X : DynTensor[double]) : DynTensor[double]` | Predicts a label for each row. |
| `ml.FittedDecisionTreeClassifier.predictProba` | `FittedDecisionTreeClassifier.predictProba(X : DynTensor[double]) : DynTensor[double]` | The probability of the positive class for each row. |
| `ml.FittedDecisionTreeClassifier.importance` | `FittedDecisionTreeClassifier.importance() : DynTensor[double]` | The impurity decrease of each feature, scaled to sum to one. |

### FittedRandomForestClassifier

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedRandomForestClassifier.predict` | `FittedRandomForestClassifier.predict(X : DynTensor[double]) : DynTensor[double]` | The majority vote of the trees for each row. |
| `ml.FittedRandomForestClassifier.predictProba` | `FittedRandomForestClassifier.predictProba(X : DynTensor[double]) : DynTensor[double]` | The mean positive-class probability of the trees. |
| `ml.FittedRandomForestClassifier.accuracy` | `FittedRandomForestClassifier.accuracy(X : DynTensor[double], y : DynTensor[double]) : double` | The fraction of predictions that equal the labels. |
| `ml.FittedRandomForestClassifier.importance` | `FittedRandomForestClassifier.importance() : DynTensor[double]` | The mean impurity decrease of each feature, scaled to sum to one. |

### FittedRandomForestRegressor

| Member | Signature | What it does |
|---|---|---|
| `ml.FittedRandomForestRegressor.predict` | `FittedRandomForestRegressor.predict(X : DynTensor[double]) : DynTensor[double]` | The mean prediction of the trees for each row. |
| `ml.FittedRandomForestRegressor.r2Score` | `FittedRandomForestRegressor.r2Score(X : DynTensor[double], y : DynTensor[double]) : double` | The coefficient of determination, $R^{2}$. |
| `ml.FittedRandomForestRegressor.importance` | `FittedRandomForestRegressor.importance() : DynTensor[double]` | The mean impurity decrease of each feature, scaled to sum to one. |

### CalibrationCurve

| Member | Signature | What it does |
|---|---|---|
| `ml.CalibrationCurve.fractions` | `CalibrationCurve.fractions() : DynTensor[double]` | The observed positive fraction of each bin. |
| `ml.CalibrationCurve.means` | `CalibrationCurve.means() : DynTensor[double]` | The mean predicted probability of each bin. |
| `ml.CalibrationCurve.counts` | `CalibrationCurve.counts() : DynTensor[double]` | The number of rows in each bin. |
| `ml.CalibrationCurve.expectedCalibrationError` | `CalibrationCurve.expectedCalibrationError() : double` | The weighted gap between the observed frequency and the mean probability. |

### ConformalRegressor

| Member | Signature | What it does |
|---|---|---|
| `ml.ConformalRegressor.halfWidth` | `ConformalRegressor.halfWidth() : double` | The calibrated distance from the prediction to either end. |
| `ml.ConformalRegressor.predict` | `ConformalRegressor.predict(X : DynTensor[double]) : DynTensor[double]` | The point prediction for each row. |
| `ml.ConformalRegressor.interval` | `ConformalRegressor.interval(X : DynTensor[double]) : (DynTensor[double], DynTensor[double])` | The lower and upper ends for each row. |

### Chains

| Member | Signature | What it does |
|---|---|---|
| `ml.Chains.length` | `Chains.length() : Int` | The number of kept steps. |
| `ml.Chains.dimension` | `Chains.dimension() : Int` | The number of parameters. |
| `ml.Chains.trace` | `Chains.trace(parameter : Int) : List[double]` | One column of the chain. |
| `ml.Chains.mean` | `Chains.mean() : List[double]` | The mean of each parameter. |
| `ml.Chains.sd` | `Chains.sd() : List[double]` | The sample standard deviation of each parameter. |
| `ml.Chains.quantile` | `Chains.quantile(parameter : Int, q : double) : double` | A quantile of one parameter. |
| `ml.Chains.acceptance` | `Chains.acceptance() : double` | Accepted proposals over all proposals. |
| `ml.Chains.summary` | `Chains.summary() : List[String]` | One line per parameter, then the acceptance line. |

