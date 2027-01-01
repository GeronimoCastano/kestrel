# std.kesnet

Deep learning in Kestrel: tensors that record operations, reverse-mode autograd,
layers, losses and optimizers, all native code.

```kestrel
import std.kesnet.{Linear, ReLU, Sequential, mseLoss}
import std.kesnet.optim.{Adam, StepLR}
import std.random

Variable.seed(11)
let inputs := Variable.fromTensor(Tensor([1.0, 2.0, 2.0, 1.0, 4.0, 3.0, 5.0, 6.0], shape = (4, 2)))
let expected := Variable.fromTensor(Tensor([8.0, 7.0, 18.0, 29.0], shape = (4, 1)))

let model := Sequential([box(Linear(2, 16)), box(ReLU()), box(Linear(16, 1))])
let mut optimizer := Adam(model.parameters(), 0.03)

for (epoch in range(200)) {
    let loss := mseLoss(model.forward(inputs), expected)
    optimizer.zeroGrad()
    loss.backward()
    optimizer.step()
    if epoch % 50 == 0 {
        print(f"epoch {epoch}: loss {loss.item()}")
    }
}
```

A model is a `Module`: a class with `forward`, and the parameters it registers.
`Sequential` runs its children in order. `box` wraps a value so a
`List[Module]` can hold different subclasses.

This is the guide. The [reference](kesnet-api.md) lists every member of `std.kesnet` with its signature and arguments.

## Variables

| Call | Meaning |
|---|---|
| `Variable.fromTensor(t)` | A value that records the operations applied to it. |
| `Variable.seed(n)` | Fixes the random initialisation, so a run is reproducible. |
| `v.data()` | The tensor it holds. |
| `v.item()` | The single number in a one-element value. |
| `loss.backward()` | Fills every gradient by walking back through the graph. |
| `v.zeroGrad()` | Clears the gradients of a value and the ones it depends on. |
| `Variable.setDefaultDType("float32")` | New values hold 32-bit numbers, as published models do. The default is `float64`. |
| `v.to("float32")`, `v.to("mps")` | The value in another type, or on the GPU of a Mac. |
| `Variable.hasDevice("mps")` | Whether this computer has that GPU. |

## Modules

| Method | Meaning |
|---|---|
| `module.forward(x)` | The forward pass. |
| `module.parameters()` | The `Variable`s that training updates. |
| `module.parameterCount()` | How many numbers that is. |
| `module.train()`, `module.eval()` | Switch dropout and normalisation to training or inference. |
| `module.zeroGrad()` | Clear every gradient under the module. |
| `module.summary()` | A line per child with its shapes. |
| `module.namedState()` | Every value with its name, as a file of weights holds them. |
| `module.to("mps")`, `module.to("float32")` | Moves the weights to the GPU of a Mac, or to another type. |

A class of your own calls `super()` first, and then names each layer that has weights, as in
`this.state.add("conv1", this.conv1)`. [KesNet](../../KESNET.md#defining-a-model) has an example.

## Models from PyTorch and Hugging Face

```kestrel
import std.kesnet.{loadSafetensors, saveSafetensors}

Variable.setDefaultDType("float32")
let model := MyNet()
loadSafetensors(model, "model.safetensors")?
if Variable.hasDevice("mps") { model.to("mps") }
model.eval()
saveSafetensors(model, "copy.safetensors")?
```

| Function | Meaning |
|---|---|
| `loadSafetensors(model, path, rename = name => name, strict = true)` | Fills a model. Names and shapes must match; `strict = false` takes what the two have in common. |
| `saveSafetensors(model, path, rename = name => name)` | Writes a file that `safetensors.torch.load_file` opens. |
| `readSafetensors(path)` | A `Map[String, Variable]` of everything in a file. |
| `writeSafetensors(path, values)` | Writes such a map. |

## Layers

| Group | Classes |
|---|---|
| Dense | `Linear(inFeatures, outFeatures)` |
| Activations | `ReLU`, `LeakyReLU`, `ELU`, `GELU`, `SiLU`, `Sigmoid`, `Tanh`, `Softmax`, `LogSoftmax` |
| Shape | `Flatten`, `Identity` |
| Regularisation | `Dropout(probability)` |
| Convolution | `Conv1d`, `Conv2d`, `ConvTranspose1d`, `ConvTranspose2d`, `Upsample`, `ZeroPad2d`, `MaxPool2d`, `AvgPool2d`, `AdaptiveAvgPool2d` |
| Normalisation | `BatchNorm1d`, `BatchNorm2d`, `LayerNorm`, `GroupNorm`, `RMSNorm` |
| Sequence | `Sequential`, `ModuleList` |
| Attention | `Embedding`, `MultiheadAttention`, `TransformerEncoderLayer`, `TransformerEncoder`; `causal = true`, `causalMask` and `paddingMask` hide steps |
| Recurrent | `RNNCell`, `RNN`, `LSTMCell`, `LSTM`, `GRUCell`, `GRU`; `layers = 2` and `bidirectional = true` stack them |

Every layer is a `Module`, so it can go into `Sequential`.

## Losses

| Function | Meaning |
|---|---|
| `mseLoss(prediction, target)` | Mean squared error. |
| `l1Loss(prediction, target)` | Mean absolute error. |
| `crossEntropy(logits, target)` | Softmax and negative log-likelihood together. |
| `nllLoss(logProbabilities, target)` | Negative log-likelihood of already normalised logits. |
| `binaryCrossEntropy(logits, target)` | Binary cross-entropy from logits. |

The classes `MSELoss`, `L1Loss`, `CrossEntropyLoss`, `NLLLoss` and
`BCEWithLogitsLoss` wrap the same functions. They implement the `Loss` trait,
which declares `forward(prediction, target)`, so a `Trainer` accepts any of
them. `meanSquaredError(a, b)` returns a plain `double`, for reporting.

## Optimizers and schedules

| Class | Meaning |
|---|---|
| `SGD(parameters, learningRate)` | Plain gradient descent, with momentum when asked. |
| `Adam`, `AdamW` | Adaptive moments, with and without decoupled weight decay. |
| `RMSprop`, `Adagrad`, `Adadelta`, `Adamax` | The other adaptive methods. |
| `StepLR(optimizer, stepSize, gamma)` | Multiply the rate by `gamma` every `stepSize` steps. |
| `MultiStepLR(optimizer, milestones, gamma)` | Multiply once for each milestone the schedule passes. |
| `ExponentialLR(optimizer, gamma)` | Multiply by `gamma` on every step. |
| `CosineAnnealingLR(optimizer, totalSteps, minimum)` | A half cosine from the starting rate to `minimum`. |
| `ReduceLROnPlateau(optimizer, factor, patience, minimum)` | Lower the rate when a metric stops improving. |

An optimizer is created from the model's parameters and then stepped after each
`backward`:

```kestrel
let mut optimizer := Adam(model.parameters(), 0.03)
optimizer.zeroGrad()
loss.backward()
optimizer.step()
```

## Training kit

The kit adds schedules, gradient clipping, early stopping, a training loop and
checkpoints. All of it lives in `std.kesnet.optim`. A schedule does not own the
optimizer: `step(optimizer)` receives it, so one schedule works next to a
`Trainer`, which already owns its optimizer.

### Scheduler

`Scheduler` is the base class of the fixed-step schedules. It counts the calls
to `step` in `completedSteps`.

| Member | Meaning |
|---|---|
| `step(optimizer)` | Advance the schedule and write the new rate into the optimizer. |
| `learningRate(optimizer)` | The rate the optimizer holds now. |
| `steps()` | How many times `step` has run. |

### StepLR

`StepLR(stepSize, gamma = 0.1)` keeps the current rate for the first
`stepSize - 1` steps, multiplies it by `gamma` at step `stepSize`, and repeats
that pattern.

| Argument | Meaning |
|---|---|
| `stepSize` | How many steps each rate lasts. A value of zero or less leaves the rate unchanged. |
| `gamma` | The factor applied at every boundary. |

```kestrel
let mut schedule := StepLR(20, 0.5)
for (step in range(20)) { schedule.step(optimizer) }
print(schedule.learningRate(optimizer))  // 0.05 when the optimizer started at 0.1
```

### ExponentialLR

`ExponentialLR(gamma)` multiplies the current rate by `gamma` on every step.

| Argument | Meaning |
|---|---|
| `gamma` | The factor applied on every step. |

```kestrel
let mut schedule := ExponentialLR(0.9)
schedule.step(optimizer)
print(schedule.learningRate(optimizer))  // 0.09 when the optimizer started at 0.1
```

### CosineAnnealingLR

`CosineAnnealingLR(totalSteps, initial, minimum = 0.0)` follows a half
cosine from `initial` to `minimum` over `totalSteps` steps. It stays at
`minimum` after the last step.

| Argument | Meaning |
|---|---|
| `totalSteps` | The number of steps the cosine covers. |
| `initial` | The rate at the first step. |
| `minimum` | The rate reached at `totalSteps` and kept after it. |

```kestrel
let mut schedule := CosineAnnealingLR(100, 0.1, 0.001)
for (step in range(120)) { schedule.step(optimizer) }
print(schedule.learningRate(optimizer))  // 0.001
```

### MultiStepLR

`MultiStepLR(milestones, gamma = 0.1)` multiplies the current rate by `gamma`
once after each milestone has passed.

| Argument | Meaning |
|---|---|
| `milestones` | Step numbers at which the rate drops. |
| `gamma` | The factor applied at every milestone. |

```kestrel
let mut schedule := MultiStepLR([30, 60], 0.1)
for (step in range(30)) { schedule.step(optimizer) }
print(schedule.learningRate(optimizer))  // a tenth of the starting rate after milestone 30
```

### ReduceLROnPlateau

`ReduceLROnPlateau(factor = 0.1, patience = 10, minimum = 1e-6)` lowers the
rate after a metric stops improving. It reads the metric in
`step(optimizer, metric)`.

| Argument | Meaning |
|---|---|
| `factor` | The multiplier applied when the metric stalls. |
| `patience` | How many non-improving calls to accept before lowering. |
| `minimum` | The lowest rate the schedule writes. |

```kestrel
let mut schedule := ReduceLROnPlateau(0.5, 2)
schedule.step(optimizer, validationLoss)
```

### clipGradNorm

`clipGradNorm(parameters, maxNorm) : double` measures the global L2 norm of the
gradients and scales them down when the norm exceeds `maxNorm`. It returns the
norm from before clipping, so a caller can log it.

| Argument | Meaning |
|---|---|
| `parameters` | The `Variable`s whose gradients are clipped. |
| `maxNorm` | The largest norm allowed. A value of zero or less skips clipping. |

```kestrel
let norm := clipGradNorm(model.parameters(), 1.0)
print(norm)
```

### clipGradValue

`clipGradValue(parameters, maxValue) : void` clamps every gradient element into
`[-maxValue, maxValue]`.

| Argument | Meaning |
|---|---|
| `parameters` | The `Variable`s whose gradients are clipped. |
| `maxValue` | The bound applied to each element. A negative value skips clipping. |

```kestrel
clipGradValue(model.parameters(), 0.5)
```

### EarlyStopping

`EarlyStopping(patience = 5, minDelta = 0.0)` tracks a metric where lower is
better.

| Member | Meaning |
|---|---|
| `shouldStop(metric)` | Record a value and return whether the run should stop. |
| `best()` | The lowest value seen, or `1e300` before the first call. |
| `badEpochs()` | How many calls in a row have not improved. |
| `reset()` | Forget the history and start again. |

An improvement has to beat the best value by at least `minDelta`. The run stops
once `badEpochs()` reaches `patience`.

```kestrel
let mut early := EarlyStopping(2, 0.001)
for (epoch in range(100)) {
    let validation := evaluate()
    if early.shouldStop(validation) { break }
}
```

### Trainer

`Trainer(model, optimizer, loss)` owns one model, one optimizer and one loss.
The type parameters keep the concrete classes, so the fields still work with
the rest of the library.

| Member | Meaning |
|---|---|
| `batch(input, target)` | One forward pass, loss, backward pass and optimizer step. Returns the batch loss. |
| `epoch(pairs)` | Runs every `(input, target)` pair and returns the mean batch loss. |
| `history()` | The batch losses in the order they were recorded. |
| `step()` | How many batches have run. |

A `Trainer` owns its optimizer, and a schedule borrows it for each step, so the
two work in one loop:

```kestrel
import std.kesnet.{Linear, ReLU, Sequential, MSELoss}
import std.kesnet.optim.{SGD, Trainer, StepLR}
import std.random.{Rng}

Variable.seed(7)
let mut rng := Rng.seeded(11)
let mut xs : Array[double] = Array.empty()
let mut ys : Array[double] = Array.empty()
for (i in range(8)) {
    let x1 := rng.uniform(0.0 - 1.0, 1.0)
    let x2 := rng.uniform(0.0 - 1.0, 1.0)
    xs.append(x1)
    xs.append(x2)
    ys.append(2.0 * x1 - 3.0 * x2 + 0.5)
}
let inputs := Variable.fromArray(xs, (8, 2))
let targets := Variable.fromArray(ys, (8, 1))
let model := Sequential([box(Linear(2, 8)), box(ReLU()), box(Linear(8, 1))])
let parameters := model.parameters()
let mut trainer := Trainer(model, SGD(parameters, 0.2), MSELoss())
let mut schedule := StepLR(2, 0.5)
let mut pairs : Array[(Variable, Variable)] = Array.empty()
pairs.append((inputs, targets))
let mut rates : Array[double] = Array.empty()
let mut first := 0.0
let mut last := 0.0
for (epoch in range(4)) {
    last = trainer.epoch(pairs.toList())
    if epoch == 0 { first = last }
    schedule.step(trainer.optimizer)
    rates.append(trainer.optimizer.learningRate)
}
print((rates[0] - 0.2).abs() < 0.000000001)
print((rates[1] - 0.1).abs() < 0.000000001)
print((rates[2] - 0.1).abs() < 0.000000001)
print((rates[3] - 0.05).abs() < 0.000000001)
print(last < first)
```

It prints five `true` values: the rate halves at steps 2 and 4, and the loss
falls over the four epochs.

`model` moves into the trainer. Read it back through `trainer.model`.

### saveCheckpoint

`saveCheckpoint(path, model, optimizer, step) : void or Error with Effects`
writes every model parameter, the optimizer state and the step count. Tensors
land in `path.model.N` and `path.optimizer.N`; the step count goes to
`path.step`.

| Argument | Meaning |
|---|---|
| `path` | The prefix shared by the checkpoint files. |
| `model` | The model whose parameters are written. |
| `optimizer` | The optimizer whose buffers are written. |
| `step` | The step count stored next to the tensors. |

```kestrel
saveCheckpoint("runs/trial-1", model, optimizer, 40)?
```

### loadCheckpoint

`loadCheckpoint(path, model, optimizer) : Int or Error with Effects` restores
the files written by `saveCheckpoint` and returns the stored step count. It
checks every expected file first, so a missing checkpoint returns an `Error`
instead of stopping the program.

| Argument | Meaning |
|---|---|
| `path` | The prefix shared by the checkpoint files. |
| `model` | The model that receives the parameters. |
| `optimizer` | The optimizer that receives its buffers. |

```kestrel
let step := loadCheckpoint("runs/trial-1", restored, restoredOptimizer)?
```

### stateArrays and restoreState

Every optimizer exposes `stateArrays() : List[Variable]`, the buffers a
checkpoint has to carry, and `restoreState(sources)` copies them back. `SGD`
stores momentum, `Adam`, `AdamW` and `Adamax` store both moments and the step
counter, `RMSprop` stores its square average and velocity, `Adagrad` stores the
square average, and `Adadelta` stores both square averages. An optimizer
without state returns an empty list.

```kestrel
let buffers := optimizer.stateArrays()
optimizer.restoreState(buffers)
```

## Data

| Call | Meaning |
|---|---|
| `TensorDataset(features, labels)` | Paired tensors. |
| `DataLoader(dataset, batchSize)` | Iterates it in batches. |
| `fromDataFrame(frame, features, target)` | Builds a dataset from a frame. |
| `trainTestSplit(dataset, testCount, seed = 0)` | Splits into train and test. |


The complete member list, with every signature and argument, is in the [std.kesnet reference](kesnet-api.md).

## Notes

- Everything is eager: each operation runs when it is written, and the graph is
  recorded for `backward`.
- Gradients live on the `Variable`, not in a separate context.
- Training uses `float64` or `float32` numbers; a shape mismatch stops with a diagnostic that
  names both shapes.
