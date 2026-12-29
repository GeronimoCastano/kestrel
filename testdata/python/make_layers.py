"""Writes layers.safetensors, which tests/kesnet_layers.rs reads: for each layer its weights, one input,
the output of PyTorch and the gradients.

Run it with PyTorch and safetensors installed: python3 make_layers.py
"""

import os

import torch
from safetensors.torch import save_file
from torch import nn

torch.manual_seed(1)


class First(nn.Module):
    """The first of the values that a layer returns."""

    def __init__(self, inner):
        super().__init__()
        self.inner = inner

    def forward(self, x):
        return self.inner(x)[0]


LAYERS = {
    "linear":(nn.Linear(5,3),(4,2,5)),
    "conv2d":(nn.Conv2d(4,6,3,stride=2,padding=1,groups=2),(2,4,9,8)),
    "dilated":(nn.Conv2d(3,5,3,padding=2,dilation=2),(2,3,7,8)),
    "conv1d":(nn.Conv1d(4,6,3,stride=2,padding=1),(2,4,11)),
    "up1d":(nn.ConvTranspose1d(4,6,4,stride=2,padding=1),(2,4,7)),
    "up2d":(nn.ConvTranspose2d(4,6,3,stride=2,padding=1,output_padding=1,groups=2),(2,4,5,6)),
    "batch":(nn.BatchNorm2d(3),(4,3,5,5)),
    "batch1":(nn.BatchNorm1d(3),(4,3,6)),
    "layer":(nn.LayerNorm(6),(2,3,6)),
    "group":(nn.GroupNorm(2,6),(2,6,4,5)),
    "nearest":(nn.Upsample(scale_factor=2),(2,3,4,5)),
    "bilinear":(nn.Upsample(scale_factor=3,mode="bilinear"),(2,3,4,5)),
    "rms":(nn.RMSNorm(6,eps=1e-5),(2,3,6)),
    "pad":(nn.ZeroPad2d((0,1,2,1)),(2,3,4,5)),
    "lstm":(First(nn.LSTM(3,4,num_layers=2,bidirectional=True)),(5,2,3)),
    "gru":(First(nn.GRU(3,4,num_layers=2,bidirectional=True)),(5,2,3)),
    "rnn":(First(nn.RNN(3,4)),(5,2,3)),
    "encoder":(nn.TransformerEncoderLayer(8,2,32,dropout=0.0,norm_first=True,batch_first=True),(2,5,8)),
    "gelu":(nn.GELU(),(4,50)),"silu":(nn.SiLU(),(4,50)),"elu":(nn.ELU(),(4,50)),"softmax":(nn.Softmax(1),(4,50)),
    "logsoftmax":(nn.LogSoftmax(0),(4,50)),"sigmoid":(nn.Sigmoid(),(4,50)),"tanh":(nn.Tanh(),(4,50)),"leaky":(nn.LeakyReLU(),(4,50)),
    "maxpool":(nn.MaxPool2d(3,2,1),(2,3,8,9)),"maxpool2":(nn.MaxPool2d(2),(2,3,7,6)),"maxpool3":(nn.MaxPool2d(3,1,1),(2,3,5,5)),"adaptive":(nn.AdaptiveAvgPool2d((3,2)),(2,3,8,9)),
}

found = {}
for name, (layer, shape) in LAYERS.items():
    x = (torch.randn(shape) * 2).requires_grad_(True)
    inner = layer.inner if isinstance(layer, First) else layer
    for key, value in inner.state_dict().items():
        if "num_batches" not in key:
            found[f"{name}.weights.{key}"] = value.clone()
    y = layer(x)
    # Different numbers for each output, so that a gradient in the wrong place shows.
    scale = torch.randn_like(y)
    (y * scale).sum().backward()
    found |= {f"{name}.in": x.detach(), f"{name}.out": y.detach(), f"{name}.scale": scale, f"{name}.slope": x.grad}
    for key, value in inner.named_parameters():
        found[f"{name}.slopes.{key}"] = value.grad
    for key, value in inner.state_dict().items():
        if "running" in key:
            found[f"{name}.after.{key}"] = value
path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "layers.safetensors")
save_file({key: value.contiguous().clone() for key, value in found.items()}, path)
