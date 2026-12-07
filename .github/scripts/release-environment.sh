#!/usr/bin/env bash
# Refuses to go on unless the GitHub environment `release` is set up the way
# docs/BETA.md ("The owner's approval") describes, so a run that would sign
# with the updater key never meets an environment GitHub made on the spot
# (GitHub creates a missing environment, with no rules, the first time a job
# names it) or one whose rules were loosened:
#
#   - exactly one required-reviewers rule, whose only reviewer is the
#     repository owner (no other user, no team), and admins cannot bypass;
#   - "Prevent self-review" off: the owner starts the runs he approves, so
#     with it on nobody could approve and every run would wait 30 days;
#   - only the branch `main` and tags `v*` may deploy to it.
#
# The approval itself is GitHub's: the signing jobs name the environment, and
# GitHub holds them until the owner approves. This check only makes sure that
# rule exists before a run asks for it.
#
#   GH_TOKEN=... GITHUB_REPOSITORY=owner/repo OWNER=owner .github/scripts/release-environment.sh
#
# Needs a token that can read the repository's environments (in a workflow:
# `permissions: actions: read`). For tests, RELEASE_ENV_JSON and
# RELEASE_ENV_POLICIES name files that stand in for the two API answers.
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
owner="${OWNER:?OWNER is not set}"
allowed="branch:main tag:v*"
how="the owner's steps in docs/BETA.md, \"The owner's approval\""

if [ -n "${RELEASE_ENV_JSON:-}" ]; then
  env_json="$(cat "$RELEASE_ENV_JSON")"
elif ! env_json="$(gh api "repos/$repo/environments/release" 2>&1)"; then
  echo "::error::$repo has no readable environment 'release' ($env_json). Nothing that signs runs until it exists with $owner as its only required reviewer: $how."
  exit 1
fi

problems=()
if [ "$(jq -r '.can_admins_bypass' <<< "$env_json")" != "false" ]; then
  problems+=("admins can bypass it (turn off \"Allow administrators to bypass configured protection rules\")")
fi
if ! jq -e --arg owner "$owner" \
  '[.protection_rules[]? | select(.type == "required_reviewers")]
   | length == 1
     and (.[0].reviewers | length == 1)
     and .[0].reviewers[0].type == "User"
     and .[0].reviewers[0].reviewer.login == $owner' \
  <<< "$env_json" > /dev/null; then
  problems+=("its required reviewers are not exactly $owner (one rule, one reviewer, no other user or team)")
fi
if [ "$(jq -r '[.protection_rules[]? | select(.type == "required_reviewers") | .prevent_self_review] | any' <<< "$env_json")" != "false" ]; then
  problems+=("\"Prevent self-review\" is on: $owner starts the runs he approves, so nobody could approve them and each would wait 30 days (turn it off)")
fi
if [ "$(jq -r '.deployment_branch_policy.custom_branch_policies // false' <<< "$env_json")" != "true" ]; then
  problems+=("it does not limit which branches and tags may deploy (it must allow only $allowed)")
else
  if [ -n "${RELEASE_ENV_POLICIES:-}" ]; then
    policies_json="$(cat "$RELEASE_ENV_POLICIES")"
  elif ! policies_json="$(gh api "repos/$repo/environments/release/deployment-branch-policies" 2>&1)"; then
    echo "::error::Could not read the deployment rules of the environment 'release' of $repo ($policies_json); nothing that signs runs until they can be checked: $how."
    exit 1
  fi
  policies="$(jq -r '[.branch_policies[] | "\(.type // "branch"):\(.name)"] | sort | join(" ")' <<< "$policies_json")"
  if [ "$policies" != "$allowed" ]; then
    problems+=("its deployment rules are '$policies', not exactly $allowed")
  fi
fi

if [ "${#problems[@]}" -gt 0 ]; then
  for problem in "${problems[@]}"; do
    echo "::error::The environment 'release' of $repo: $problem. See $how."
  done
  exit 1
fi
echo "The environment 'release' waits for $owner's approval alone, admins cannot bypass it, and only $allowed may use it."
