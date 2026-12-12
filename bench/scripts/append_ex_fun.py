#!/usr/bin/env python3
"""Append one public function to an Elixir module file (a real code edit for the incremental build bench).

Usage: python3 append_ex_fun.py <file.ex> <n> [prefix]
"""
import sys

p, i = sys.argv[1], sys.argv[2]
prefix = sys.argv[3] if len(sys.argv) > 3 else "bench_edit"
s = open(p).read().rstrip()
assert s.endswith("end"), p
open(p, "w").write(s[:-3] + f'  @doc false\n  def {prefix}_{i}, do: "edit {i}"\nend\n')
