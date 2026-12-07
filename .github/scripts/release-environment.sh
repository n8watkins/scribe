#!/usr/bin/env bash
# Refuses to go on unless the GitHub environment `release` is set up the way
# docs/BETA.md ("The owner's approval") describes, so a run that would sign
# with the updater key never meets an environment GitHub made on the spot
# (GitHub creates a missing environment, with no rules, the first time a job
# names it) or one whose rules were loosened:
#
#   - the repository owner is a required reviewer, and admins cannot bypass;
#   - only the branch `main` and tags `v*` may deploy to it.
#
# The approval itself is GitHub's: the signing jobs name the environment, and
# GitHub holds them until the owner approves. This check only makes sure that
# rule exists before a run asks for it.
#
#   GH_TOKEN=... GITHUB_REPOSITORY=owner/repo OWNER=owner .github/scripts/release-environment.sh
#
# Needs a token that can read the repository's environments (in a workflow:
# `permissions: actions: read`).
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
owner="${OWNER:?OWNER is not set}"
how="the owner's steps in docs/BETA.md, \"The owner's approval\""

if ! env_json="$(gh api "repos/$repo/environments/release" 2>&1)"; then
  echo "::error::$repo has no readable environment 'release' ($env_json). Nothing that signs runs until it exists with $owner as its required reviewer: $how."
  exit 1
fi

problems=()
if [ "$(jq -r '.can_admins_bypass' <<< "$env_json")" != "false" ]; then
  problems+=("admins can bypass it (turn off \"Allow administrators to bypass configured protection rules\")")
fi
if ! jq -e --arg owner "$owner" \
  '[.protection_rules[]? | select(.type == "required_reviewers") | .reviewers[]? | select(.type == "User") | .reviewer.login] | index($owner) != null' \
  <<< "$env_json" > /dev/null; then
  problems+=("$owner is not a required reviewer")
fi
if [ "$(jq -r '.deployment_branch_policy.custom_branch_policies // false' <<< "$env_json")" != "true" ]; then
  problems+=("it does not limit which branches and tags may deploy (it must allow only the branch main and tags v*)")
else
  policies="$(gh api "repos/$repo/environments/release/deployment-branch-policies" \
    --jq '[.branch_policies[] | "\(.type // "branch"):\(.name)"] | sort | join(" ")')"
  if [ "$policies" != "branch:main tag:v*" ]; then
    problems+=("its deployment rules are '$policies', not exactly the branch main and tags v*")
  fi
fi

if [ "${#problems[@]}" -gt 0 ]; then
  for problem in "${problems[@]}"; do
    echo "::error::The environment 'release' of $repo: $problem. See $how."
  done
  exit 1
fi
echo "The environment 'release' waits for $owner's approval, admins cannot bypass it, and only main and v* tags may use it."
