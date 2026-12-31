# Python Bindings Examples

## Prerequisites

Build and install the Python bindings:

```bash
cd bindings/python
pip install maturin
maturin develop
```

## basic.py

Basic example demonstrating local embedded database usage.

```bash
python examples/basic.py
```

## concurrent_writes.py

MVCC mode: 16 concurrent writers using `BEGIN CONCURRENT` with conflict retry.

```bash
python examples/concurrent_writes.py
```

