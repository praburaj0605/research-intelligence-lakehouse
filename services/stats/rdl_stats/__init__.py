"""Deterministic, allow-listed statistical analyses (TD-028).

The engine runs no code it is given: a request names one analysis from
``ANALYSES`` and its parameters. Input is one Parquet file; output is one
canonical JSON document on stdout.
"""

ENGINE_VERSION = "1"
