# std.kesnet reference

Part of [`std.kesnet`](kesnet.md); this page lists its members, the guide explains the workflow.

Every public member of `std.kesnet`, `std.kesnet.data` and `std.kesnet.optim`.

Three module paths make up the library, and each binds the last part of its
path when it is imported:

| Path | Import | Names in code |
|---|---|---|
| `std.kesnet` | `import std.kesnet` | `kesnet.Linear`, `kesnet.mseLoss` |
| `std.kesnet.data` | `import std.kesnet.data` | `data.TensorDataset`, `data.fromDataFrame` |
| `std.kesnet.optim` | `import std.kesnet.optim` | `optim.Adam`, `optim.StepLR` |

A selective import brings the names in unqualified: after
`import std.kesnet.optim.{Adam, StepLR}` you write `Adam(...)` and `StepLR(...)`.
The `std.` prefix is optional, so `import kesnet.optim.{Adam}` is the same import.
In the tables below, `kesnet.optim.Adam` is the full path from the package root.

A model chains too: `Sequential([...])` of layers, then `forward`, then a loss,
then `backward` and `step` on the optimizer.

```kestrel
let model := Sequential([box(Linear(2, 16)), box(ReLU()), box(Linear(16, 1))])
let loss := mseLoss(model.forward(inputs), expected)
optimizer.zeroGrad()
loss.backward()
optimizer.step()
```


## kesnet

### Types

- `kesnet.Network`: The trait a module implements: a forward pass.
- `kesnet.Loss`: The trait a loss implements: a forward pass from a prediction and a target.
- `kesnet.StateEntry`: One named value of a model.
- `kesnet.ModuleState`: The weights of a layer and their names, in `this.state`.
- `kesnet.Module`: A neural-network block: a forward pass and registered parameters.
- `kesnet.Identity`: A layer that returns its input.
- `kesnet.Linear`: A dense layer.
- `kesnet.ReLU`: The rectified linear unit.
- `kesnet.LeakyReLU`: ReLU with a small slope below zero.
- `kesnet.ELU`: The exponential linear unit.
- `kesnet.GELU`: The Gaussian error linear unit.
- `kesnet.SiLU`: The sigmoid linear unit.
- `kesnet.Sigmoid`: The logistic sigmoid.
- `kesnet.Tanh`: The hyperbolic tangent.
- `kesnet.Softmax`: Softmax over one axis.
- `kesnet.LogSoftmax`: The logarithm of softmax, computed stably.
- `kesnet.Flatten`: Reshapes a tensor into one dimension per sample.
- `kesnet.Dropout`: Randomly zeroes inputs during training.
- `kesnet.Sequential`: A module that runs its children in order.
- `kesnet.ModuleList`: A module that holds a list of children.
- `kesnet.MSELoss`: Mean squared error as a loss module.
- `kesnet.L1Loss`: Mean absolute error as a loss module.
- `kesnet.CrossEntropyLoss`: Softmax plus negative log-likelihood.
- `kesnet.NLLLoss`: Negative log-likelihood of normalised logits.
- `kesnet.BCEWithLogitsLoss`: Binary cross-entropy from logits.
- `kesnet.Conv2d`: A two-dimensional convolution layer.
- `kesnet.Conv1d`: A one-dimensional convolution layer.
- `kesnet.ConvTranspose1d`: A convolution that makes a sequence longer.
- `kesnet.ConvTranspose2d`: A convolution that makes a picture larger.
- `kesnet.Upsample`: Makes a picture larger without weights.
- `kesnet.ZeroPad2d`: Puts zeros around a picture.
- `kesnet.RMSNorm`: Divides by the root mean square of the last axis.
- `kesnet.MaxPool2d`: A 2-D max-pooling layer.
- `kesnet.AvgPool2d`: A 2-D average-pooling layer.
- `kesnet.AdaptiveAvgPool2d`: Average pooling to a fixed output size.
- `kesnet.BatchNorm2d`: Batch normalisation over channels of a 4-D tensor.
- `kesnet.BatchNorm1d`: Batch normalisation over the features of a 2-D tensor.
- `kesnet.LayerNorm`: Normalisation over the last dimensions.
- `kesnet.GroupNorm`: Normalisation over groups of channels.
- `kesnet.Embedding`: A lookup table from indices to vectors.
- `kesnet.MultiheadAttention`: Multi-head scaled dot-product attention.
- `kesnet.TransformerEncoderLayer`: One transformer encoder block.
- `kesnet.TransformerEncoder`: A stack of transformer encoder blocks.
- `kesnet.LSTMCell`: One step of an LSTM.
- `kesnet.LSTM`: An LSTM over a sequence.
- `kesnet.GRUCell`: One step of a GRU.
- `kesnet.GRU`: A GRU over a sequence.
- `kesnet.RNNCell`: One step of a vanilla recurrent network.
- `kesnet.RNN`: A recurrent network over a sequence.
- `kesnet.MLP`: A multi-layer perceptron.

### Module

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Module.addParameter` | `Module.addParameter(parameter : Variable) : void` | Registers a parameter with a module. |
| `kesnet.Module.parameters` | `Module.parameters() : List[Variable]` | The parameter variables of the module. |
| `kesnet.Module.parameterCount` | `Module.parameterCount() : Int` | How many parameters the module has. |
| `kesnet.Module.train` | `Module.train() : void` | Switches the module to training mode. |
| `kesnet.Module.eval` | `Module.eval() : void` | Switches the module to inference mode. |
| `kesnet.Module.zeroGrad` | `Module.zeroGrad() : void` | Clears the gradients. |
| `kesnet.Module.forward` | `Module.forward(x : Variable) : Variable` | The forward pass of the module. |
| `kesnet.Module.namedState` | `Module.namedState() : List[StateEntry]` | Every value of the module with its name. |
| `kesnet.Module.to` | `Module.to(target : String) : void` | Moves the weights to a device or a type, in place. |
| `kesnet.Module.summary` | `Module.summary() : String` | A one-line summary of the module. |

### ModuleState

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ModuleState.add` | `ModuleState.add(name : String, value : Variable) : void` | Adds a value that the optimizer trains. |
| `kesnet.ModuleState.add` | `ModuleState.add[T : Network](name : String, layer : T) : void` | Adds the weights of a layer, as `name.weight`. |
| `kesnet.ModuleState.add` | `ModuleState.add[T : Network](name : String, layers : List[T]) : void` | Adds a list of layers, as `name.0.weight`. |
| `kesnet.ModuleState.addBoxes` | `ModuleState.addBoxes(name : String, layers : List[Box[dyn Network]]) : void` | The same for layers of different classes. |
| `kesnet.ModuleState.addBuffer` | `ModuleState.addBuffer(name : String, value : Variable) : void` | Adds a value that the optimizer leaves alone. |

### StateEntry

| Member | Signature | What it does |
|---|---|---|
| `kesnet.StateEntry` | `StateEntry(name : String, values : List[Variable], trained : Bool)` | `values` holds one Variable, or several that a file stores as one. |

### Loss

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Loss.forward` | `Loss.forward(prediction : Variable, target : Variable) : Variable` | The loss of a prediction against a target. |

### Identity

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Identity.forward` | `Identity.forward(x : Variable) : Variable` | The forward pass of the module. |

### Linear

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Linear.forward` | `Linear.forward(x : Variable) : Variable` | The forward pass of the module. |

### ReLU

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ReLU.forward` | `ReLU.forward(x : Variable) : Variable` | The forward pass of the module. |

### LeakyReLU

| Member | Signature | What it does |
|---|---|---|
| `kesnet.LeakyReLU.forward` | `LeakyReLU.forward(x : Variable) : Variable` | The forward pass of the module. |

### ELU

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ELU.forward` | `ELU.forward(x : Variable) : Variable` | The forward pass of the module. |

### GELU

| Member | Signature | What it does |
|---|---|---|
| `kesnet.GELU.forward` | `GELU.forward(x : Variable) : Variable` | The forward pass of the module. |

### SiLU

| Member | Signature | What it does |
|---|---|---|
| `kesnet.SiLU.forward` | `SiLU.forward(x : Variable) : Variable` | The forward pass of the module. |

### Sigmoid

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Sigmoid.forward` | `Sigmoid.forward(x : Variable) : Variable` | The forward pass of the module. |

### Tanh

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Tanh.forward` | `Tanh.forward(x : Variable) : Variable` | The forward pass of the module. |

### Softmax

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Softmax.forward` | `Softmax.forward(x : Variable) : Variable` | The forward pass of the module. |

### LogSoftmax

| Member | Signature | What it does |
|---|---|---|
| `kesnet.LogSoftmax.forward` | `LogSoftmax.forward(x : Variable) : Variable` | The forward pass of the module. |

### Flatten

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Flatten.forward` | `Flatten.forward(x : Variable) : Variable` | The forward pass of the module. |

### Dropout

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Dropout.forward` | `Dropout.forward(x : Variable) : Variable` | The forward pass of the module. |

### Sequential

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Sequential.forward` | `Sequential.forward(x : Variable) : Variable` | The forward pass of the module. |

### ModuleList

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ModuleList.forward` | `ModuleList.forward(x : Variable) : Variable` | The forward pass of the module. |

### MSELoss

| Member | Signature | What it does |
|---|---|---|
| `kesnet.MSELoss.forward` | `MSELoss.forward(prediction : Variable, target : Variable) : Variable` | The forward pass of the module. |

### L1Loss

| Member | Signature | What it does |
|---|---|---|
| `kesnet.L1Loss.forward` | `L1Loss.forward(prediction : Variable, target : Variable) : Variable` | The forward pass of the module. |

### CrossEntropyLoss

| Member | Signature | What it does |
|---|---|---|
| `kesnet.CrossEntropyLoss.forward` | `CrossEntropyLoss.forward(logits : Variable, target : Variable) : Variable` | The forward pass of the module. |

### NLLLoss

| Member | Signature | What it does |
|---|---|---|
| `kesnet.NLLLoss.forward` | `NLLLoss.forward(logProbabilities : Variable, target : Variable) : Variable` | The forward pass of the module. |

### BCEWithLogitsLoss

| Member | Signature | What it does |
|---|---|---|
| `kesnet.BCEWithLogitsLoss.forward` | `BCEWithLogitsLoss.forward(logits : Variable, target : Variable) : Variable` | The forward pass of the module. |

### Functions

| Member | Signature | What it does |
|---|---|---|
| `kesnet.relu` | `std.kesnet.relu(x : Variable) : Variable` | The ReLU activation. |
| `kesnet.sigmoid` | `std.kesnet.sigmoid(x : Variable) : Variable` | The sigmoid activation. |
| `kesnet.tanh` | `std.kesnet.tanh(x : Variable) : Variable` | The hyperbolic tangent. |
| `kesnet.gelu` | `std.kesnet.gelu(x : Variable) : Variable` | The GELU activation. |
| `kesnet.silu` | `std.kesnet.silu(x : Variable) : Variable` | The SiLU activation. |
| `kesnet.softmax` | `std.kesnet.softmax(x : Variable, axis : Int) : Variable` | The softmax activation. |
| `kesnet.logSoftmax` | `std.kesnet.logSoftmax(x : Variable, axis : Int) : Variable` | The logarithm of softmax, computed stably. |
| `kesnet.linear` | `std.kesnet.linear(x : Variable, weight : Variable, bias : Option[Variable]) : Variable` | A linear transform of a variable. |
| `kesnet.mseLoss` | `std.kesnet.mseLoss(prediction : Variable, target : Variable) : Variable` | Mean squared error as a loss value. |
| `kesnet.l1Loss` | `std.kesnet.l1Loss(prediction : Variable, target : Variable) : Variable` | Mean absolute error as a loss value. |
| `kesnet.causalMask` | `std.kesnet.causalMask(steps : Int) : Variable` | A mask that hides later steps, shaped `(steps, steps)`. |
| `kesnet.paddingMask` | `std.kesnet.paddingMask(lengths : List[Int], steps : Int) : Variable` | A mask that hides the filler behind short sequences, shaped `(batch, 1, 1, steps)`. |
| `kesnet.crossEntropy` | `std.kesnet.crossEntropy(logits : Variable, target : Variable) : Variable` | Softmax then negative log-likelihood. |
| `kesnet.nllLoss` | `std.kesnet.nllLoss(logProbabilities : Variable, target : Variable) : Variable` | Negative log-likelihood of normalised logits. |
| `kesnet.binaryCrossEntropy` | `std.kesnet.binaryCrossEntropy(logits : Variable, target : Variable) : Variable` | Binary cross-entropy from logits. |
| `kesnet.cat` | `std.kesnet.cat(values : List[Variable], axis : Int) : Variable` | Joins variables along an axis. |
| `kesnet.stack` | `std.kesnet.stack(values : List[Variable], axis : Int) : Variable` | Stacks values along a new axis. |
| `kesnet.loadSafetensors` | `std.kesnet.loadSafetensors(model : Module, path : String, rename : (String) -> String, strict : Bool) : void or Error with Effects` | Fills a model with the weights of a file. |
| `kesnet.saveSafetensors` | `std.kesnet.saveSafetensors(model : Module, path : String, rename : (String) -> String) : void or Error with Effects` | Writes the weights of a model. |
| `kesnet.readSafetensors` | `std.kesnet.readSafetensors(path : String) : Map[String, Variable] or Error with Effects` | Every value in a file, by name. |
| `kesnet.writeSafetensors` | `std.kesnet.writeSafetensors(path : String, values : Map[String, Variable]) : void or Error with Effects` | Writes values by name. |
| `kesnet.saveParameters` | `std.kesnet.saveParameters(module : Module, path : String) : void with Effects` | Saves the module parameters to a path. |
| `kesnet.loadParameters` | `std.kesnet.loadParameters(module : Module, path : String) : void with Effects` | Loads saved parameters into a module. |
| `kesnet.accuracy` | `std.kesnet.accuracy(logits : Variable, targets : Variable) : double` | The fraction of predictions that equal the labels. |
| `kesnet.meanAbsoluteError` | `std.kesnet.meanAbsoluteError(prediction : Variable, target : Variable) : double` | The mean absolute error. |
| `kesnet.meanSquaredError` | `std.kesnet.meanSquaredError(prediction : Variable, target : Variable) : double` | The mean squared error. |
| `kesnet.xavierUniform` | `std.kesnet.xavierUniform(weight : Variable) : void` | Xavier uniform initialisation. |
| `kesnet.kaimingUniform` | `std.kesnet.kaimingUniform(weight : Variable) : void` | Kaiming uniform initialisation. |
| `kesnet.normalInit` | `std.kesnet.normalInit(weight : Variable, mean : double, sigma : double) : void` | Normal initialisation. |
| `kesnet.zerosInit` | `std.kesnet.zerosInit(weight : Variable) : void` | Initialisation with zeros. |
| `kesnet.onesInit` | `std.kesnet.onesInit(weight : Variable) : void` | Initialisation with ones. |

### Conv2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Conv2d.forward` | `Conv2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### Conv1d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Conv1d.forward` | `Conv1d.forward(x : Variable) : Variable` | The forward pass of the module. |

### ConvTranspose1d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ConvTranspose1d.forward` | `ConvTranspose1d.forward(x : Variable) : Variable` | The forward pass of the module. |

### ConvTranspose2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ConvTranspose2d.forward` | `ConvTranspose2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### Upsample

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Upsample.forward` | `Upsample.forward(x : Variable) : Variable` | The forward pass of the module. |

### ZeroPad2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.ZeroPad2d.forward` | `ZeroPad2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### MaxPool2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.MaxPool2d.forward` | `MaxPool2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### AvgPool2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.AvgPool2d.forward` | `AvgPool2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### AdaptiveAvgPool2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.AdaptiveAvgPool2d.forward` | `AdaptiveAvgPool2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### BatchNorm2d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.BatchNorm2d.forward` | `BatchNorm2d.forward(x : Variable) : Variable` | The forward pass of the module. |

### BatchNorm1d

| Member | Signature | What it does |
|---|---|---|
| `kesnet.BatchNorm1d.forward` | `BatchNorm1d.forward(x : Variable) : Variable` | The forward pass of the module. |

### LayerNorm

| Member | Signature | What it does |
|---|---|---|
| `kesnet.LayerNorm.forward` | `LayerNorm.forward(x : Variable) : Variable` | The forward pass of the module. |

### GroupNorm

| Member | Signature | What it does |
|---|---|---|
| `kesnet.GroupNorm.forward` | `GroupNorm.forward(x : Variable) : Variable` | The forward pass of the module. |

### RMSNorm

| Member | Signature | What it does |
|---|---|---|
| `kesnet.RMSNorm.forward` | `RMSNorm.forward(x : Variable) : Variable` | The forward pass of the module. |

### Embedding

| Member | Signature | What it does |
|---|---|---|
| `kesnet.Embedding.forward` | `Embedding.forward(x : Variable) : Variable` | The forward pass of the module. |

### MultiheadAttention

| Member | Signature | What it does |
|---|---|---|
| `kesnet.MultiheadAttention.forward` | `MultiheadAttention.forward(x : Variable) : Variable` | The forward pass of the module. |
| `kesnet.MultiheadAttention.attend` | `MultiheadAttention.attend(x : Variable, mask : Option[Variable] = None) : Variable` | The forward pass with a mask that is added to the attention scores. |

### TransformerEncoderLayer

| Member | Signature | What it does |
|---|---|---|
| `kesnet.TransformerEncoderLayer.forward` | `TransformerEncoderLayer.forward(x : Variable) : Variable` | The forward pass of the module. |
| `kesnet.TransformerEncoderLayer.attend` | `TransformerEncoderLayer.attend(x : Variable, mask : Option[Variable] = None) : Variable` | The forward pass with a mask that is added to the attention scores. |

### TransformerEncoder

| Member | Signature | What it does |
|---|---|---|
| `kesnet.TransformerEncoder.forward` | `TransformerEncoder.forward(x : Variable) : Variable` | The forward pass of the module. |

### LSTMCell

| Member | Signature | What it does |
|---|---|---|
| `kesnet.LSTMCell.step` | `LSTMCell.step(x : Variable, hidden : Variable, cell : Variable) : (Variable, Variable)` | One step of the sequence. |
| `kesnet.LSTMCell.stepProjected` | `LSTMCell.stepProjected(projected : Variable, hidden : Variable, cell : Variable) : (Variable, Variable)` | One step, for an input that already went through the input gates. |
| `kesnet.LSTMCell.zeros` | `LSTMCell.zeros(batch : Int) : (Variable, Variable)` | The state before the first step. |

### LSTM

| Member | Signature | What it does |
|---|---|---|
| `kesnet.LSTM.forward` | `LSTM.forward(x : Variable) : Variable` | The forward pass of the module. |

### GRUCell

| Member | Signature | What it does |
|---|---|---|
| `kesnet.GRUCell.step` | `GRUCell.step(x : Variable, hidden : Variable) : Variable` | One step of the sequence. |
| `kesnet.GRUCell.zeros` | `GRUCell.zeros(batch : Int) : Variable` | The state before the first step. |

### GRU

| Member | Signature | What it does |
|---|---|---|
| `kesnet.GRU.forward` | `GRU.forward(x : Variable) : Variable` | The forward pass of the module. |

### RNNCell

| Member | Signature | What it does |
|---|---|---|
| `kesnet.RNNCell.step` | `RNNCell.step(x : Variable, hidden : Variable) : Variable` | One step of the sequence. |
| `kesnet.RNNCell.zeros` | `RNNCell.zeros(batch : Int) : Variable` | The state before the first step. |

### RNN

| Member | Signature | What it does |
|---|---|---|
| `kesnet.RNN.forward` | `RNN.forward(x : Variable) : Variable` | The forward pass of the module. |

### MLP

| Member | Signature | What it does |
|---|---|---|
| `kesnet.MLP.forward` | `MLP.forward(x : Variable) : Variable` | The forward pass of the module. |

## kesnet.optim

### Types

- `kesnet.optim.OptimizerLike`: The optimizer surface a schedule or a trainer relies on.
- `kesnet.optim.Optimizer`: The base class of the gradient-descent optimizers.
- `kesnet.optim.SGD`: Gradient descent, with optional momentum.
- `kesnet.optim.Adam`: The Adam optimizer.
- `kesnet.optim.AdamW`: Adam with decoupled weight decay.
- `kesnet.optim.RMSprop`: The RMSprop optimizer.
- `kesnet.optim.Adagrad`: The Adagrad optimizer.
- `kesnet.optim.Adadelta`: The Adadelta optimizer.
- `kesnet.optim.Adamax`: The Adamax optimizer.
- `kesnet.optim.Scheduler`: The base class of the fixed-step schedules.
- `kesnet.optim.StepLR`: A schedule that scales the rate every fixed number of steps.
- `kesnet.optim.MultiStepLR`: A schedule that scales the rate at several milestones.
- `kesnet.optim.ExponentialLR`: A schedule that scales the rate every step.
- `kesnet.optim.CosineAnnealingLR`: A cosine schedule from the starting rate to the minimum rate.
- `kesnet.optim.ReduceLROnPlateau`: A schedule that lowers the rate when a metric stalls.
- `kesnet.optim.EarlyStopping`: Stops a run when a metric stops improving.
- `kesnet.optim.Trainer`: A model, an optimizer and a loss with a batch loop.

### OptimizerLike

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.OptimizerLike.currentLearningRate` | `OptimizerLike.currentLearningRate() : double` | The rate the optimizer holds. |
| `kesnet.optim.OptimizerLike.setLearningRate` | `OptimizerLike.setLearningRate(value : double) : void` | Sets the learning rate. |
| `kesnet.optim.OptimizerLike.zeroGrad` | `OptimizerLike.zeroGrad() : void` | Clears the gradients. |
| `kesnet.optim.OptimizerLike.step` | `OptimizerLike.step() : void` | Updates the parameters. |
| `kesnet.optim.OptimizerLike.stateArrays` | `OptimizerLike.stateArrays() : List[Variable]` | The buffers a checkpoint carries. |
| `kesnet.optim.OptimizerLike.restoreState` | `OptimizerLike.restoreState(sources : List[Variable]) : void` | Copies checkpoint buffers back into the optimizer. |

### Optimizer

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Optimizer.zeroGrad` | `Optimizer.zeroGrad() : void` | Clears the gradients. |
| `kesnet.optim.Optimizer.currentLearningRate` | `Optimizer.currentLearningRate() : double` | The rate the optimizer holds. |
| `kesnet.optim.Optimizer.setLearningRate` | `Optimizer.setLearningRate(value : double) : void` | Sets the learning rate. |
| `kesnet.optim.Optimizer.step` | `Optimizer.step() : void` | Updates the parameters; subclasses override it. |
| `kesnet.optim.Optimizer.parameterCount` | `Optimizer.parameterCount() : Int` | How many parameters the optimizer updates. |
| `kesnet.optim.Optimizer.stateArrays` | `Optimizer.stateArrays() : List[Variable]` | The optimizer buffers, empty by default. |
| `kesnet.optim.Optimizer.restoreState` | `Optimizer.restoreState(sources : List[Variable]) : void` | Copies buffers back, a no-op by default. |

### SGD

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.SGD.step` | `SGD.step() : void` | Updates the parameters. |
| `kesnet.optim.SGD.stateArrays` | `SGD.stateArrays() : List[Variable]` | The momentum buffers. |
| `kesnet.optim.SGD.restoreState` | `SGD.restoreState(sources : List[Variable]) : void` | Copies the momentum buffers back. |

### Adam

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Adam.step` | `Adam.step() : void` | Updates the parameters. |
| `kesnet.optim.Adam.stateArrays` | `Adam.stateArrays() : List[Variable]` | Both moment buffers and the step counter. |
| `kesnet.optim.Adam.restoreState` | `Adam.restoreState(sources : List[Variable]) : void` | Copies the moments and the step counter back. |

### AdamW

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.AdamW.step` | `AdamW.step() : void` | Updates the parameters. |
| `kesnet.optim.AdamW.stateArrays` | `AdamW.stateArrays() : List[Variable]` | Both moment buffers and the step counter. |
| `kesnet.optim.AdamW.restoreState` | `AdamW.restoreState(sources : List[Variable]) : void` | Copies the moments and the step counter back. |

### RMSprop

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.RMSprop.step` | `RMSprop.step() : void` | Updates the parameters. |
| `kesnet.optim.RMSprop.stateArrays` | `RMSprop.stateArrays() : List[Variable]` | The squared-gradient average and the velocity buffers. |
| `kesnet.optim.RMSprop.restoreState` | `RMSprop.restoreState(sources : List[Variable]) : void` | Copies the averages and velocities back. |

### Adagrad

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Adagrad.step` | `Adagrad.step() : void` | Updates the parameters. |
| `kesnet.optim.Adagrad.stateArrays` | `Adagrad.stateArrays() : List[Variable]` | The squared-gradient buffers. |
| `kesnet.optim.Adagrad.restoreState` | `Adagrad.restoreState(sources : List[Variable]) : void` | Copies the squared gradients back. |

### Adadelta

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Adadelta.step` | `Adadelta.step() : void` | Updates the parameters. |
| `kesnet.optim.Adadelta.stateArrays` | `Adadelta.stateArrays() : List[Variable]` | Both squared-average buffers. |
| `kesnet.optim.Adadelta.restoreState` | `Adadelta.restoreState(sources : List[Variable]) : void` | Copies both squared averages back. |

### Adamax

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Adamax.step` | `Adamax.step() : void` | Updates the parameters. |
| `kesnet.optim.Adamax.stateArrays` | `Adamax.stateArrays() : List[Variable]` | Both moment buffers and the step counter. |
| `kesnet.optim.Adamax.restoreState` | `Adamax.restoreState(sources : List[Variable]) : void` | Copies the moments and the step counter back. |

### Scheduler

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Scheduler.step` | `Scheduler.step(optimizer : Optimizer) : void` | Advances the schedule and writes the new rate. |
| `kesnet.optim.Scheduler.learningRate` | `Scheduler.learningRate(optimizer : Optimizer) : double` | The rate the optimizer holds now. |
| `kesnet.optim.Scheduler.steps` | `Scheduler.steps() : Int` | How many times `step` has run. |

### StepLR

`StepLR(stepSize, gamma)`.

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.StepLR.step` | `StepLR.step(optimizer : Optimizer) : void` | Multiplies the rate by `gamma` every `stepSize` steps. |
| `kesnet.optim.StepLR.lastLearningRate` | `StepLR.lastLearningRate(optimizer : Optimizer) : double` | The rate the optimizer used last. |

### MultiStepLR

`MultiStepLR(milestones, gamma)`.

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.MultiStepLR.step` | `MultiStepLR.step(optimizer : Optimizer) : void` | Applies one factor after each milestone. |

### ExponentialLR

`ExponentialLR(gamma)`.

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.ExponentialLR.step` | `ExponentialLR.step(optimizer : Optimizer) : void` | Multiplies the rate by `gamma` on every step. |

### CosineAnnealingLR

`CosineAnnealingLR(totalSteps, initial, minimum)`.

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.CosineAnnealingLR.step` | `CosineAnnealingLR.step(optimizer : Optimizer) : void` | Writes the half-cosine rate, then stays at `minimum`. |

### ReduceLROnPlateau

`ReduceLROnPlateau(factor, patience, minimum)`.

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.ReduceLROnPlateau.step` | `ReduceLROnPlateau.step(optimizer : Optimizer, metric : double) : void` | Records a metric and lowers the rate after a stall. |

### EarlyStopping

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.EarlyStopping.shouldStop` | `EarlyStopping.shouldStop(metric : double) : Bool` | Records a value and reports whether the run should stop. |
| `kesnet.optim.EarlyStopping.best` | `EarlyStopping.best() : double` | The lowest value seen. |
| `kesnet.optim.EarlyStopping.badEpochs` | `EarlyStopping.badEpochs() : Int` | How many calls in a row have not improved. |
| `kesnet.optim.EarlyStopping.reset` | `EarlyStopping.reset() : void` | Forgets the history. |

### Trainer

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.Trainer.batch` | `Trainer.batch(input : Variable, target : Variable) : double` | One forward pass, loss, backward pass and optimizer step. |
| `kesnet.optim.Trainer.epoch` | `Trainer.epoch(pairs : List[(Variable, Variable)]) : double` | Runs every pair and returns the mean batch loss. |
| `kesnet.optim.Trainer.history` | `Trainer.history() : List[double]` | The recorded batch losses. |
| `kesnet.optim.Trainer.step` | `Trainer.step() : Int` | How many batches have run. |

### Functions

| Member | Signature | What it does |
|---|---|---|
| `kesnet.optim.clipGradNorm` | `std.kesnet.optim.clipGradNorm(parameters : List[Variable], maxNorm : double) : double` | Scales the gradients to `maxNorm` and returns the norm before clipping. |
| `kesnet.optim.clipGradValue` | `std.kesnet.optim.clipGradValue(parameters : List[Variable], maxValue : double) : void` | Clamps every gradient element into `[-maxValue, maxValue]`. |
| `kesnet.optim.saveCheckpoint` | `std.kesnet.optim.saveCheckpoint(path : String, model : Module, optimizer : Optimizer, step : Int) : void or Error with Effects` | Writes the model, the optimizer state and the step count. |
| `kesnet.optim.loadCheckpoint` | `std.kesnet.optim.loadCheckpoint(path : String, model : Module, mut optimizer : Optimizer) : Int or Error with Effects` | Restores a checkpoint and returns its step count. |
| `kesnet.optim.warmupRate` | `std.kesnet.optim.warmupRate(base : double, step : Int, warmupSteps : Int) : double` | A learning rate that warms up over the first steps. |

## kesnet.data

### Types

- `kesnet.data.TensorDataset`: Paired feature and label tensors.
- `kesnet.data.DataLoader`: Iterates a dataset in batches.

### TensorDataset

| Member | Signature | What it does |
|---|---|---|
| `kesnet.data.TensorDataset.length` | `TensorDataset.length() : Int` | How many values. |
| `kesnet.data.TensorDataset.featureCount` | `TensorDataset.featureCount() : Int` | How many features the dataset has. |
| `kesnet.data.TensorDataset.targetCount` | `TensorDataset.targetCount() : Int` | The number of target values. |
| `kesnet.data.TensorDataset.targetRank` | `TensorDataset.targetRank() : Int` | The rank of the target matrix. |

### DataLoader

| Member | Signature | What it does |
|---|---|---|
| `kesnet.data.DataLoader.batches` | `DataLoader.batches() : Array[(Variable, Variable)]` | The batches of a data loader. |
| `kesnet.data.DataLoader.length` | `DataLoader.length() : Int` | How many values. |
| `kesnet.data.DataLoader.reset` | `DataLoader.reset() : void` | Resets the state. |

### Functions

| Member | Signature | What it does |
|---|---|---|
| `kesnet.data.fromDataFrame` | `std.kesnet.data.fromDataFrame(frame : DataFrame, features : List[String], target : String) : TensorDataset or Error` | A dataset built from a frame. |
| `kesnet.data.trainTestSplit` | `std.kesnet.data.trainTestSplit(dataset : TensorDataset, testCount : Int, seed : Int) : (TensorDataset, TensorDataset)` | Splits a dataset into training and test parts. |
