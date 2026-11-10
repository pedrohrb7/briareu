#!/bin/sh
# Creates the throwaway Node project the leader-feature example works on: one module, one test,
# committed on `main`. Usage: ./seed.sh [directory]   (default: $TMPDIR/briareu-leader-example)
# The directory must not exist yet, so nothing of yours is ever overwritten.
set -eu

dir="${1:-${TMPDIR:-/tmp}/briareu-leader-example}"
if [ -e "$dir" ]; then
  echo "seed.sh: $dir already exists; remove it or pass another directory" >&2
  exit 1
fi

mkdir -p "$dir/src" "$dir/test"
cd "$dir"

cat > package.json <<'JSON'
{
  "name": "briareu-leader-example",
  "version": "1.0.0",
  "private": true,
  "type": "module",
  "scripts": {
    "test": "node --test"
  }
}
JSON

cat > src/math.js <<'JS'
/** Adds two numbers. */
export function add(a, b) {
  return a + b;
}
JS

cat > test/math.test.js <<'JS'
import { test } from "node:test";
import assert from "node:assert/strict";

import { add } from "../src/math.js";

test("add sums two numbers", () => {
  assert.equal(add(2, 3), 5);
});
JS

cat > README.md <<'MD'
# Math

A tiny module for the Briareu leader example.
MD

git init -q -b main
git add .
git -c user.name="Briareu example" -c user.email="example@localhost" commit -q -m "A tiny math module"
echo "$dir"
