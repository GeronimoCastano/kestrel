'use strict';

// Generated from src/kesnet_optim.kes by tools/export_kesnet_metadata.js.
const entries = [
  {
    "name": "Optimizer",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Optimizer",
    "parameters": [],
    "documentation": "Shared optimizer surface. Subclasses write `step`."
  },
  {
    "name": "parameters",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Optimizer",
    "field": true,
    "signature": "Optimizer.parameters : List[Variable]",
    "parameters": [],
    "documentation": "Field parameters of Optimizer."
  },
  {
    "name": "learningRate",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Optimizer",
    "field": true,
    "signature": "Optimizer.learningRate : double",
    "parameters": [],
    "documentation": "Field learningRate of Optimizer."
  },
  {
    "name": "Optimizer",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Optimizer(parameters : List[Variable], learningRate : double = 0.01) : Optimizer",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.01"
    ],
    "documentation": "Shared optimizer surface. Subclasses write `step`."
  },
  {
    "name": "zeroGrad",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.zeroGrad() : void",
    "parameters": [],
    "documentation": "Member of Optimizer."
  },
  {
    "name": "currentLearningRate",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.currentLearningRate() : double",
    "parameters": [],
    "documentation": "Member of Optimizer."
  },
  {
    "name": "setLearningRate",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.setLearningRate(value : double) : void",
    "parameters": [
      "value : double"
    ],
    "documentation": "Member of Optimizer."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.step() : void",
    "parameters": [],
    "documentation": "Member of Optimizer."
  },
  {
    "name": "parameterCount",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.parameterCount() : Int",
    "parameters": [],
    "documentation": "Member of Optimizer."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "The per-parameter buffers that a checkpoint has to carry, in a stable order. An optimizer without state returns an empty list."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Optimizer",
    "signature": "Optimizer.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Copies buffers written by `stateArrays` back into this optimizer. The caller passes the same list, in the same order, that `stateArrays` returned when the checkpoint was saved."
  },
  {
    "name": "SGD",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "SGD",
    "parameters": [],
    "documentation": "Stochastic gradient descent with optional momentum, Nesterov momentum and L2 weight decay."
  },
  {
    "name": "momentum",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "SGD",
    "field": true,
    "signature": "SGD.momentum : double",
    "parameters": [],
    "documentation": "Field momentum of SGD."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "SGD",
    "field": true,
    "signature": "SGD.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of SGD."
  },
  {
    "name": "nesterov",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "SGD",
    "field": true,
    "signature": "SGD.nesterov : Bool",
    "parameters": [],
    "documentation": "Field nesterov of SGD."
  },
  {
    "name": "velocities",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "SGD",
    "field": true,
    "signature": "SGD.velocities : Array[Variable]",
    "parameters": [],
    "documentation": "Field velocities of SGD."
  },
  {
    "name": "SGD",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "SGD(parameters : List[Variable], learningRate : double = 0.01, momentum : double = 0.0, weightDecay : double = 0.0, nesterov : Bool = false) : SGD",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.01",
      "momentum : double = 0.0",
      "weightDecay : double = 0.0",
      "nesterov : Bool = false"
    ],
    "documentation": "Stochastic gradient descent with optional momentum, Nesterov momentum and L2 weight decay."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "SGD",
    "signature": "SGD.step() : void",
    "parameters": [],
    "documentation": "Member of SGD."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "SGD",
    "signature": "SGD.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of SGD."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "SGD",
    "signature": "SGD.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of SGD."
  },
  {
    "name": "Adam",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Adam",
    "parameters": [],
    "documentation": "Adam with bias-corrected first and second moments."
  },
  {
    "name": "beta1",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.beta1 : double",
    "parameters": [],
    "documentation": "Field beta1 of Adam."
  },
  {
    "name": "beta2",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.beta2 : double",
    "parameters": [],
    "documentation": "Field beta2 of Adam."
  },
  {
    "name": "epsilon",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.epsilon : double",
    "parameters": [],
    "documentation": "Field epsilon of Adam."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of Adam."
  },
  {
    "name": "firstMoments",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.firstMoments : Array[Variable]",
    "parameters": [],
    "documentation": "Field firstMoments of Adam."
  },
  {
    "name": "secondMoments",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.secondMoments : Array[Variable]",
    "parameters": [],
    "documentation": "Field secondMoments of Adam."
  },
  {
    "name": "steps",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adam",
    "field": true,
    "signature": "Adam.steps : Int",
    "parameters": [],
    "documentation": "Field steps of Adam."
  },
  {
    "name": "Adam",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Adam(parameters : List[Variable], learningRate : double = 0.001, beta1 : double = 0.9, beta2 : double = 0.999, epsilon : double = 0.00000001, weightDecay : double = 0.0) : Adam",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.001",
      "beta1 : double = 0.9",
      "beta2 : double = 0.999",
      "epsilon : double = 0.00000001",
      "weightDecay : double = 0.0"
    ],
    "documentation": "Adam with bias-corrected first and second moments."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adam",
    "signature": "Adam.step() : void",
    "parameters": [],
    "documentation": "Member of Adam."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adam",
    "signature": "Adam.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of Adam."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adam",
    "signature": "Adam.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of Adam."
  },
  {
    "name": "AdamW",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "AdamW",
    "parameters": [],
    "documentation": "AdamW: Adam's moments with decoupled weight decay."
  },
  {
    "name": "beta1",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.beta1 : double",
    "parameters": [],
    "documentation": "Field beta1 of AdamW."
  },
  {
    "name": "beta2",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.beta2 : double",
    "parameters": [],
    "documentation": "Field beta2 of AdamW."
  },
  {
    "name": "epsilon",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.epsilon : double",
    "parameters": [],
    "documentation": "Field epsilon of AdamW."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of AdamW."
  },
  {
    "name": "firstMoments",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.firstMoments : Array[Variable]",
    "parameters": [],
    "documentation": "Field firstMoments of AdamW."
  },
  {
    "name": "secondMoments",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.secondMoments : Array[Variable]",
    "parameters": [],
    "documentation": "Field secondMoments of AdamW."
  },
  {
    "name": "steps",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "AdamW",
    "field": true,
    "signature": "AdamW.steps : Int",
    "parameters": [],
    "documentation": "Field steps of AdamW."
  },
  {
    "name": "AdamW",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "AdamW(parameters : List[Variable], learningRate : double = 0.001, beta1 : double = 0.9, beta2 : double = 0.999, epsilon : double = 0.00000001, weightDecay : double = 0.01) : AdamW",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.001",
      "beta1 : double = 0.9",
      "beta2 : double = 0.999",
      "epsilon : double = 0.00000001",
      "weightDecay : double = 0.01"
    ],
    "documentation": "AdamW: Adam's moments with decoupled weight decay."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "AdamW",
    "signature": "AdamW.step() : void",
    "parameters": [],
    "documentation": "Member of AdamW."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "AdamW",
    "signature": "AdamW.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of AdamW."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "AdamW",
    "signature": "AdamW.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of AdamW."
  },
  {
    "name": "RMSprop",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "RMSprop",
    "parameters": [],
    "documentation": "RMSprop: a leaky average of squared gradients."
  },
  {
    "name": "alpha",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "RMSprop",
    "field": true,
    "signature": "RMSprop.alpha : double",
    "parameters": [],
    "documentation": "Field alpha of RMSprop."
  },
  {
    "name": "epsilon",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "RMSprop",
    "field": true,
    "signature": "RMSprop.epsilon : double",
    "parameters": [],
    "documentation": "Field epsilon of RMSprop."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "RMSprop",
    "field": true,
    "signature": "RMSprop.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of RMSprop."
  },
  {
    "name": "momentum",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "RMSprop",
    "field": true,
    "signature": "RMSprop.momentum : double",
    "parameters": [],
    "documentation": "Field momentum of RMSprop."
  },
  {
    "name": "squares",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "RMSprop",
    "field": true,
    "signature": "RMSprop.squares : Array[Variable]",
    "parameters": [],
    "documentation": "Field squares of RMSprop."
  },
  {
    "name": "velocities",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "RMSprop",
    "field": true,
    "signature": "RMSprop.velocities : Array[Variable]",
    "parameters": [],
    "documentation": "Field velocities of RMSprop."
  },
  {
    "name": "RMSprop",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "RMSprop(parameters : List[Variable], learningRate : double = 0.01, alpha : double = 0.99, epsilon : double = 0.00000001, weightDecay : double = 0.0, momentum : double = 0.0) : RMSprop",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.01",
      "alpha : double = 0.99",
      "epsilon : double = 0.00000001",
      "weightDecay : double = 0.0",
      "momentum : double = 0.0"
    ],
    "documentation": "RMSprop: a leaky average of squared gradients."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "RMSprop",
    "signature": "RMSprop.step() : void",
    "parameters": [],
    "documentation": "Member of RMSprop."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "RMSprop",
    "signature": "RMSprop.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of RMSprop."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "RMSprop",
    "signature": "RMSprop.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of RMSprop."
  },
  {
    "name": "Adagrad",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Adagrad",
    "parameters": [],
    "documentation": "Adagrad: accumulated squared gradients, one per parameter."
  },
  {
    "name": "epsilon",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adagrad",
    "field": true,
    "signature": "Adagrad.epsilon : double",
    "parameters": [],
    "documentation": "Field epsilon of Adagrad."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adagrad",
    "field": true,
    "signature": "Adagrad.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of Adagrad."
  },
  {
    "name": "squares",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adagrad",
    "field": true,
    "signature": "Adagrad.squares : Array[Variable]",
    "parameters": [],
    "documentation": "Field squares of Adagrad."
  },
  {
    "name": "Adagrad",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Adagrad(parameters : List[Variable], learningRate : double = 0.01, epsilon : double = 0.00000001, weightDecay : double = 0.0) : Adagrad",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.01",
      "epsilon : double = 0.00000001",
      "weightDecay : double = 0.0"
    ],
    "documentation": "Adagrad: accumulated squared gradients, one per parameter."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adagrad",
    "signature": "Adagrad.step() : void",
    "parameters": [],
    "documentation": "Member of Adagrad."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adagrad",
    "signature": "Adagrad.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of Adagrad."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adagrad",
    "signature": "Adagrad.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of Adagrad."
  },
  {
    "name": "Adadelta",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Adadelta",
    "parameters": [],
    "documentation": "Adadelta: a window of accumulated gradients and updates."
  },
  {
    "name": "rho",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adadelta",
    "field": true,
    "signature": "Adadelta.rho : double",
    "parameters": [],
    "documentation": "Field rho of Adadelta."
  },
  {
    "name": "epsilon",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adadelta",
    "field": true,
    "signature": "Adadelta.epsilon : double",
    "parameters": [],
    "documentation": "Field epsilon of Adadelta."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adadelta",
    "field": true,
    "signature": "Adadelta.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of Adadelta."
  },
  {
    "name": "gradientSquares",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adadelta",
    "field": true,
    "signature": "Adadelta.gradientSquares : Array[Variable]",
    "parameters": [],
    "documentation": "Field gradientSquares of Adadelta."
  },
  {
    "name": "updateSquares",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adadelta",
    "field": true,
    "signature": "Adadelta.updateSquares : Array[Variable]",
    "parameters": [],
    "documentation": "Field updateSquares of Adadelta."
  },
  {
    "name": "Adadelta",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Adadelta(parameters : List[Variable], learningRate : double = 1.0, rho : double = 0.95, epsilon : double = 0.000001, weightDecay : double = 0.0) : Adadelta",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 1.0",
      "rho : double = 0.95",
      "epsilon : double = 0.000001",
      "weightDecay : double = 0.0"
    ],
    "documentation": "Adadelta: a window of accumulated gradients and updates."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adadelta",
    "signature": "Adadelta.step() : void",
    "parameters": [],
    "documentation": "Member of Adadelta."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adadelta",
    "signature": "Adadelta.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of Adadelta."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adadelta",
    "signature": "Adadelta.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of Adadelta."
  },
  {
    "name": "Adamax",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Adamax",
    "parameters": [],
    "documentation": "Adamax: Adam with an infinite norm for the second moment."
  },
  {
    "name": "beta1",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.beta1 : double",
    "parameters": [],
    "documentation": "Field beta1 of Adamax."
  },
  {
    "name": "beta2",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.beta2 : double",
    "parameters": [],
    "documentation": "Field beta2 of Adamax."
  },
  {
    "name": "epsilon",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.epsilon : double",
    "parameters": [],
    "documentation": "Field epsilon of Adamax."
  },
  {
    "name": "weightDecay",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.weightDecay : double",
    "parameters": [],
    "documentation": "Field weightDecay of Adamax."
  },
  {
    "name": "firstMoments",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.firstMoments : Array[Variable]",
    "parameters": [],
    "documentation": "Field firstMoments of Adamax."
  },
  {
    "name": "secondMoments",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.secondMoments : Array[Variable]",
    "parameters": [],
    "documentation": "Field secondMoments of Adamax."
  },
  {
    "name": "steps",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Adamax",
    "field": true,
    "signature": "Adamax.steps : Int",
    "parameters": [],
    "documentation": "Field steps of Adamax."
  },
  {
    "name": "Adamax",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Adamax(parameters : List[Variable], learningRate : double = 0.002, beta1 : double = 0.9, beta2 : double = 0.999, epsilon : double = 0.00000001, weightDecay : double = 0.0) : Adamax",
    "parameters": [
      "parameters : List[Variable]",
      "learningRate : double = 0.002",
      "beta1 : double = 0.9",
      "beta2 : double = 0.999",
      "epsilon : double = 0.00000001",
      "weightDecay : double = 0.0"
    ],
    "documentation": "Adamax: Adam with an infinite norm for the second moment."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adamax",
    "signature": "Adamax.step() : void",
    "parameters": [],
    "documentation": "Member of Adamax."
  },
  {
    "name": "stateArrays",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adamax",
    "signature": "Adamax.stateArrays() : List[Variable]",
    "parameters": [],
    "documentation": "Member of Adamax."
  },
  {
    "name": "restoreState",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Adamax",
    "signature": "Adamax.restoreState(sources : List[Variable]) : void",
    "parameters": [
      "sources : List[Variable]"
    ],
    "documentation": "Member of Adamax."
  },
  {
    "name": "Scheduler",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Scheduler",
    "parameters": [],
    "documentation": "The shared surface of the fixed-step schedules. A schedule counts its own steps; `step` receives the optimizer, advances the schedule and writes the new rate into it. Passing the optimizer keeps one schedule usable with a `Trainer`, which already owns its optimizer."
  },
  {
    "name": "completedSteps",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Scheduler",
    "field": true,
    "signature": "Scheduler.completedSteps : Int",
    "parameters": [],
    "documentation": "Field completedSteps of Scheduler."
  },
  {
    "name": "Scheduler",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Scheduler() : Scheduler",
    "parameters": [],
    "documentation": "The shared surface of the fixed-step schedules. A schedule counts its own steps; `step` receives the optimizer, advances the schedule and writes the new rate into it. Passing the optimizer keeps one schedule usable with a `Trainer`, which already owns its optimizer."
  },
  {
    "name": "learningRate",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Scheduler",
    "signature": "Scheduler.learningRate(optimizer : Optimizer) : double",
    "parameters": [
      "optimizer : Optimizer"
    ],
    "documentation": "The rate the optimizer holds now."
  },
  {
    "name": "steps",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Scheduler",
    "signature": "Scheduler.steps() : Int",
    "parameters": [],
    "documentation": "How many times `step` has run."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Scheduler",
    "signature": "Scheduler.step(mut optimizer : Optimizer) : void",
    "parameters": [
      "mut optimizer : Optimizer"
    ],
    "documentation": "Member of Scheduler."
  },
  {
    "name": "StepLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "StepLR",
    "parameters": [],
    "documentation": "StepLR multiplies the current rate by `gamma` every `stepSize` steps. Step 1 keeps the initial rate; step `stepSize` applies the first factor."
  },
  {
    "name": "stepSize",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "StepLR",
    "field": true,
    "signature": "StepLR.stepSize : Int",
    "parameters": [],
    "documentation": "Field stepSize of StepLR."
  },
  {
    "name": "gamma",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "StepLR",
    "field": true,
    "signature": "StepLR.gamma : double",
    "parameters": [],
    "documentation": "Field gamma of StepLR."
  },
  {
    "name": "StepLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "StepLR(stepSize : Int, gamma : double = 0.1) : StepLR",
    "parameters": [
      "stepSize : Int",
      "gamma : double = 0.1"
    ],
    "documentation": "StepLR multiplies the current rate by `gamma` every `stepSize` steps. Step 1 keeps the initial rate; step `stepSize` applies the first factor."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "StepLR",
    "signature": "StepLR.step(mut optimizer : Optimizer) : void",
    "parameters": [
      "mut optimizer : Optimizer"
    ],
    "documentation": "Member of StepLR."
  },
  {
    "name": "lastLearningRate",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "StepLR",
    "signature": "StepLR.lastLearningRate(optimizer : Optimizer) : double",
    "parameters": [
      "optimizer : Optimizer"
    ],
    "documentation": "Member of StepLR."
  },
  {
    "name": "MultiStepLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "MultiStepLR",
    "parameters": [],
    "documentation": "MultiStepLR multiplies the current rate by `gamma` once after each milestone has passed."
  },
  {
    "name": "milestones",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "MultiStepLR",
    "field": true,
    "signature": "MultiStepLR.milestones : List[Int]",
    "parameters": [],
    "documentation": "Field milestones of MultiStepLR."
  },
  {
    "name": "gamma",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "MultiStepLR",
    "field": true,
    "signature": "MultiStepLR.gamma : double",
    "parameters": [],
    "documentation": "Field gamma of MultiStepLR."
  },
  {
    "name": "MultiStepLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "MultiStepLR(milestones : List[Int], gamma : double = 0.1) : MultiStepLR",
    "parameters": [
      "milestones : List[Int]",
      "gamma : double = 0.1"
    ],
    "documentation": "MultiStepLR multiplies the current rate by `gamma` once after each milestone has passed."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "MultiStepLR",
    "signature": "MultiStepLR.step(mut optimizer : Optimizer) : void",
    "parameters": [
      "mut optimizer : Optimizer"
    ],
    "documentation": "Member of MultiStepLR."
  },
  {
    "name": "ExponentialLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "ExponentialLR",
    "parameters": [],
    "documentation": "ExponentialLR multiplies the current rate by `gamma` on every step."
  },
  {
    "name": "gamma",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "ExponentialLR",
    "field": true,
    "signature": "ExponentialLR.gamma : double",
    "parameters": [],
    "documentation": "Field gamma of ExponentialLR."
  },
  {
    "name": "ExponentialLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "ExponentialLR(gamma : double) : ExponentialLR",
    "parameters": [
      "gamma : double"
    ],
    "documentation": "ExponentialLR multiplies the current rate by `gamma` on every step."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "ExponentialLR",
    "signature": "ExponentialLR.step(mut optimizer : Optimizer) : void",
    "parameters": [
      "mut optimizer : Optimizer"
    ],
    "documentation": "Member of ExponentialLR."
  },
  {
    "name": "CosineAnnealingLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "CosineAnnealingLR",
    "parameters": [],
    "documentation": "CosineAnnealingLR follows a half cosine from `initial` to `minimum` over `totalSteps` steps, and stays at `minimum` after the last step."
  },
  {
    "name": "totalSteps",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "CosineAnnealingLR",
    "field": true,
    "signature": "CosineAnnealingLR.totalSteps : Int",
    "parameters": [],
    "documentation": "Field totalSteps of CosineAnnealingLR."
  },
  {
    "name": "initial",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "CosineAnnealingLR",
    "field": true,
    "signature": "CosineAnnealingLR.initial : double",
    "parameters": [],
    "documentation": "Field initial of CosineAnnealingLR."
  },
  {
    "name": "minimum",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "CosineAnnealingLR",
    "field": true,
    "signature": "CosineAnnealingLR.minimum : double",
    "parameters": [],
    "documentation": "Field minimum of CosineAnnealingLR."
  },
  {
    "name": "CosineAnnealingLR",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "CosineAnnealingLR(totalSteps : Int, initial : double, minimum : double = 0.0) : CosineAnnealingLR",
    "parameters": [
      "totalSteps : Int",
      "initial : double",
      "minimum : double = 0.0"
    ],
    "documentation": "CosineAnnealingLR follows a half cosine from `initial` to `minimum` over `totalSteps` steps, and stays at `minimum` after the last step."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "CosineAnnealingLR",
    "signature": "CosineAnnealingLR.step(mut optimizer : Optimizer) : void",
    "parameters": [
      "mut optimizer : Optimizer"
    ],
    "documentation": "Member of CosineAnnealingLR."
  },
  {
    "name": "ReduceLROnPlateau",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "ReduceLROnPlateau",
    "parameters": [],
    "documentation": "ReduceLROnPlateau lowers the rate when a metric stops improving. It is driven by `step(optimizer, metric)` rather than by a fixed schedule."
  },
  {
    "name": "factor",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "ReduceLROnPlateau",
    "field": true,
    "signature": "ReduceLROnPlateau.factor : double",
    "parameters": [],
    "documentation": "Field factor of ReduceLROnPlateau."
  },
  {
    "name": "patience",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "ReduceLROnPlateau",
    "field": true,
    "signature": "ReduceLROnPlateau.patience : Int",
    "parameters": [],
    "documentation": "Field patience of ReduceLROnPlateau."
  },
  {
    "name": "minimum",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "ReduceLROnPlateau",
    "field": true,
    "signature": "ReduceLROnPlateau.minimum : double",
    "parameters": [],
    "documentation": "Field minimum of ReduceLROnPlateau."
  },
  {
    "name": "best",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "ReduceLROnPlateau",
    "field": true,
    "signature": "ReduceLROnPlateau.best : double",
    "parameters": [],
    "documentation": "Field best of ReduceLROnPlateau."
  },
  {
    "name": "waiting",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "ReduceLROnPlateau",
    "field": true,
    "signature": "ReduceLROnPlateau.waiting : Int",
    "parameters": [],
    "documentation": "Field waiting of ReduceLROnPlateau."
  },
  {
    "name": "ReduceLROnPlateau",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "ReduceLROnPlateau(factor : double = 0.1, patience : Int = 10, minimum : double = 0.000001) : ReduceLROnPlateau",
    "parameters": [
      "factor : double = 0.1",
      "patience : Int = 10",
      "minimum : double = 0.000001"
    ],
    "documentation": "ReduceLROnPlateau lowers the rate when a metric stops improving. It is driven by `step(optimizer, metric)` rather than by a fixed schedule."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "ReduceLROnPlateau",
    "signature": "ReduceLROnPlateau.step(mut optimizer : Optimizer, metric : double) : void",
    "parameters": [
      "mut optimizer : Optimizer",
      "metric : double"
    ],
    "documentation": "Member of ReduceLROnPlateau."
  },
  {
    "name": "warmupRate",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "warmupRate(base : double, step : Int, warmupSteps : Int) : double",
    "parameters": [
      "base : double",
      "step : Int",
      "warmupSteps : Int"
    ],
    "documentation": "A linear warmup followed by a constant rate; return this from `warmupRate` and assign it to an optimizer."
  },
  {
    "name": "clipGradNorm",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "clipGradNorm(parameters : List[Variable], maxNorm : double) : double",
    "parameters": [
      "parameters : List[Variable]",
      "maxNorm : double"
    ],
    "documentation": "Scales every gradient down so the global L2 norm is at most `maxNorm`, and returns the norm measured before clipping. A non-positive `maxNorm` leaves the gradients alone."
  },
  {
    "name": "clipGradValue",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "clipGradValue(parameters : List[Variable], maxValue : double) : void",
    "parameters": [
      "parameters : List[Variable]",
      "maxValue : double"
    ],
    "documentation": "Clamps every gradient element into `[-maxValue, maxValue]`. A negative `maxValue` leaves the gradients alone."
  },
  {
    "name": "EarlyStopping",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "EarlyStopping",
    "parameters": [],
    "documentation": "Stops training when a metric has not improved by `minDelta` for `patience` consecutive calls. Lower metric values are better."
  },
  {
    "name": "patience",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "EarlyStopping",
    "field": true,
    "signature": "EarlyStopping.patience : Int",
    "parameters": [],
    "documentation": "Field patience of EarlyStopping."
  },
  {
    "name": "minDelta",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "EarlyStopping",
    "field": true,
    "signature": "EarlyStopping.minDelta : double",
    "parameters": [],
    "documentation": "Field minDelta of EarlyStopping."
  },
  {
    "name": "bestMetric",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "EarlyStopping",
    "field": true,
    "signature": "EarlyStopping.bestMetric : double",
    "parameters": [],
    "documentation": "Field bestMetric of EarlyStopping."
  },
  {
    "name": "bad",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "EarlyStopping",
    "field": true,
    "signature": "EarlyStopping.bad : Int",
    "parameters": [],
    "documentation": "Field bad of EarlyStopping."
  },
  {
    "name": "started",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "EarlyStopping",
    "field": true,
    "signature": "EarlyStopping.started : Bool",
    "parameters": [],
    "documentation": "Field started of EarlyStopping."
  },
  {
    "name": "EarlyStopping",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "EarlyStopping(patience : Int = 5, minDelta : double = 0.0) : EarlyStopping",
    "parameters": [
      "patience : Int = 5",
      "minDelta : double = 0.0"
    ],
    "documentation": "Stops training when a metric has not improved by `minDelta` for `patience` consecutive calls. Lower metric values are better."
  },
  {
    "name": "shouldStop",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "EarlyStopping",
    "signature": "EarlyStopping.shouldStop(metric : double) : Bool",
    "parameters": [
      "metric : double"
    ],
    "documentation": "Records one metric value and reports whether training should stop. The first call always starts the run; an improvement of at least `minDelta` clears the counter."
  },
  {
    "name": "best",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "EarlyStopping",
    "signature": "EarlyStopping.best() : double",
    "parameters": [],
    "documentation": "Member of EarlyStopping."
  },
  {
    "name": "badEpochs",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "EarlyStopping",
    "signature": "EarlyStopping.badEpochs() : Int",
    "parameters": [],
    "documentation": "Member of EarlyStopping."
  },
  {
    "name": "reset",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "EarlyStopping",
    "signature": "EarlyStopping.reset() : void",
    "parameters": [],
    "documentation": "Member of EarlyStopping."
  },
  {
    "name": "Trainer",
    "module": "std.kesnet.optim",
    "gated": true,
    "type": true,
    "signature": "Trainer",
    "parameters": [],
    "documentation": "One model, one optimizer and one loss, with a history of the batch losses. The trainer owns the three values it is built from. The type parameters keep the concrete classes, so the fields can be handed to `saveCheckpoint`."
  },
  {
    "name": "model",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Trainer",
    "field": true,
    "signature": "Trainer.model : M",
    "parameters": [],
    "documentation": "Field model of Trainer."
  },
  {
    "name": "optimizer",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Trainer",
    "field": true,
    "signature": "Trainer.optimizer : O",
    "parameters": [],
    "documentation": "Field optimizer of Trainer."
  },
  {
    "name": "loss",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Trainer",
    "field": true,
    "signature": "Trainer.loss : L",
    "parameters": [],
    "documentation": "Field loss of Trainer."
  },
  {
    "name": "losses",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Trainer",
    "field": true,
    "signature": "Trainer.losses : Array[double]",
    "parameters": [],
    "documentation": "Field losses of Trainer."
  },
  {
    "name": "completedSteps",
    "module": "std.kesnet.optim",
    "gated": true,
    "receiver": "Trainer",
    "field": true,
    "signature": "Trainer.completedSteps : Int",
    "parameters": [],
    "documentation": "Field completedSteps of Trainer."
  },
  {
    "name": "Trainer",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "Trainer(move model : M, move optimizer : O, move loss : L) : Trainer",
    "parameters": [
      "move model : M",
      "move optimizer : O",
      "move loss : L"
    ],
    "documentation": "One model, one optimizer and one loss, with a history of the batch losses. The trainer owns the three values it is built from. The type parameters keep the concrete classes, so the fields can be handed to `saveCheckpoint`."
  },
  {
    "name": "batch",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Trainer",
    "signature": "Trainer.batch(input : Variable, target : Variable) : double",
    "parameters": [
      "input : Variable",
      "target : Variable"
    ],
    "documentation": "One forward pass, loss, backward pass and optimizer update. Returns the scalar loss of the batch and records it in `history`."
  },
  {
    "name": "epoch",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Trainer",
    "signature": "Trainer.epoch(pairs : List[(Variable, Variable)]) : double",
    "parameters": [
      "pairs : List[(Variable, Variable)]"
    ],
    "documentation": "Runs every pair through `batch` and returns the mean batch loss."
  },
  {
    "name": "history",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Trainer",
    "signature": "Trainer.history() : List[double]",
    "parameters": [],
    "documentation": "Member of Trainer."
  },
  {
    "name": "step",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "receiver": "Trainer",
    "signature": "Trainer.step() : Int",
    "parameters": [],
    "documentation": "Member of Trainer."
  },
  {
    "name": "saveCheckpoint",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "saveCheckpoint(path : String, model : Module, optimizer : Optimizer, step : Int) : void or Error with Effects",
    "parameters": [
      "path : String",
      "model : Module",
      "optimizer : Optimizer",
      "step : Int"
    ],
    "documentation": "Writes the model parameters, the optimizer state and the step count next to `path`. Tensors use the names `path.model.N` and `path.optimizer.N`; the step count is the text file `path.step`."
  },
  {
    "name": "loadCheckpoint",
    "module": "std.kesnet.optim",
    "gated": true,
    "named": true,
    "signature": "loadCheckpoint(path : String, model : Module, mut optimizer : Optimizer) : Int or Error with Effects",
    "parameters": [
      "path : String",
      "model : Module",
      "mut optimizer : Optimizer"
    ],
    "documentation": "Restores a checkpoint written by `saveCheckpoint` and returns its step count. Every expected file is checked before the first tensor is read, so a missing checkpoint reports an `Error` instead of a runtime trap."
  }
];

const names = [
  "Optimizer",
  "parameters",
  "learningRate",
  "zeroGrad",
  "currentLearningRate",
  "setLearningRate",
  "step",
  "parameterCount",
  "stateArrays",
  "restoreState",
  "SGD",
  "momentum",
  "weightDecay",
  "nesterov",
  "velocities",
  "Adam",
  "beta1",
  "beta2",
  "epsilon",
  "firstMoments",
  "secondMoments",
  "steps",
  "AdamW",
  "RMSprop",
  "alpha",
  "squares",
  "Adagrad",
  "Adadelta",
  "rho",
  "gradientSquares",
  "updateSquares",
  "Adamax",
  "Scheduler",
  "completedSteps",
  "StepLR",
  "stepSize",
  "gamma",
  "lastLearningRate",
  "MultiStepLR",
  "milestones",
  "ExponentialLR",
  "CosineAnnealingLR",
  "totalSteps",
  "initial",
  "minimum",
  "ReduceLROnPlateau",
  "factor",
  "patience",
  "best",
  "waiting",
  "warmupRate",
  "clipGradNorm",
  "clipGradValue",
  "EarlyStopping",
  "minDelta",
  "bestMetric",
  "bad",
  "started",
  "shouldStop",
  "badEpochs",
  "reset",
  "Trainer",
  "model",
  "optimizer",
  "loss",
  "losses",
  "batch",
  "epoch",
  "history",
  "saveCheckpoint",
  "loadCheckpoint"
];
const types = [
  "Optimizer",
  "SGD",
  "Adam",
  "AdamW",
  "RMSprop",
  "Adagrad",
  "Adadelta",
  "Adamax",
  "Scheduler",
  "StepLR",
  "MultiStepLR",
  "ExponentialLR",
  "CosineAnnealingLR",
  "ReduceLROnPlateau",
  "EarlyStopping",
  "Trainer"
];
const fieldTypes = new Map();
for (const entry of entries) {
  if (entry.field) fieldTypes.set(`${entry.receiver}.${entry.name}`, entry.signature.slice(entry.signature.lastIndexOf(':') + 1).trim());
}

const parents = {"SGD":"Optimizer","Adam":"Optimizer","AdamW":"Optimizer","RMSprop":"Optimizer","Adagrad":"Optimizer","Adadelta":"Optimizer","Adamax":"Optimizer","StepLR":"Scheduler","MultiStepLR":"Scheduler","ExponentialLR":"Scheduler","CosineAnnealingLR":"Scheduler"};

module.exports = { types, names, entries, fieldTypes, parents };
