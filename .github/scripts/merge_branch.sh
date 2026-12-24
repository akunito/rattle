#!/bin/bash
# Copyright 2026 Open Rattle contributors
# SPDX-License-Identifier: Apache-2.0
# Merges the head COMMIT of the branch BRANCH into main, in the checkout it is started in, and pushes nothing.
# check-branch.yml runs it in each job that needs the merge. MAIN is the commit of main that an earlier job took, so that all check
# the same merge although main moves on; empty means main as it is now.
set -e
if ! head=$(git show-ref --verify --hash "refs/remotes/origin/$BRANCH"); then
  echo "::error::This repository has no branch of the name given as 'branch'."
  exit 1
fi
if [ "$head" != "$COMMIT" ]; then
  echo "::error::The head of the branch is $head, not the commit given as 'commit'. Start the check again with its head."
  exit 1
fi
git switch --quiet --detach "${MAIN:-origin/main}"
if ! git -c user.name=check-branch -c user.email=check-branch@localhost merge --no-ff -m "Merge $COMMIT into main" "$COMMIT"; then
  echo "::error::The branch does not merge cleanly into main, so nothing was checked. Merge main into it first."
  exit 1
fi
