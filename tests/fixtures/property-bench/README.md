# property-bench fixture

A small package for the `@property` and `@bench` paths. It is not part of the
workspace; `tests/property_bench.rs` builds its own copies in a temporary
folder and uses this one for manual runs.

```sh
kestrel test . --filter additionIdentity --cases 20 --seed 7
kestrel test . --filter alwaysFails --cases 20 --seed 7
kestrel bench . --iterations 20 --warmup 2
kestrel bench . --iterations 20 --warmup 2 --baseline baseline.json
kestrel bench . --iterations 20 --warmup 2 --baseline baseline.json
```

The second test run exits 1 by design: `alwaysFails` prints its seed and
values. The first bench run writes `baseline.json`; the second compares
against it.
