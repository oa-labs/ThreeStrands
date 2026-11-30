// Reads GitHub Actions workflow files for tests, finding a job, a step, or a
// key by name. It does not parse YAML: it matches names and measures
// indentation relative to the surrounding block, so reindenting a workflow or
// reordering its jobs, steps, and keys does not change what a test finds.
// Blocks come back dedented so their own keys start at column 0.
import { readFile } from "node:fs/promises";

const indentOf = (line) => line.length - line.trimStart().length;
const isContent = (line) => line.trim() !== "" && !line.trim().startsWith("#");

/** Removes the common leading indentation of the non-blank lines. */
function dedent(lines) {
  const indents = lines.filter(isContent).map(indentOf);
  const strip = indents.length ? Math.min(...indents) : 0;
  return lines.map((line) => line.slice(Math.min(strip, indentOf(line)))).join("\n");
}

/** The lines under the first `key:` line (a mapping or list key with no inline value) matching `matcher`, up to the next line at or below its indentation. */
function childLines(lines, matcher) {
  const start = lines.findIndex((line) => isContent(line) && matcher(line));
  if (start < 0) return null;
  const parent = indentOf(lines[start]);
  const body = [];
  for (const line of lines.slice(start + 1)) {
    if (isContent(line) && indentOf(line) <= parent) break;
    body.push(line);
  }
  return body;
}

export async function readWorkflow(file) {
  return readFile(new URL(`../.github/workflows/${file}`, import.meta.url), "utf8");
}

/** The body of a job, dedented, or undefined when the workflow has no such job. */
export function job(workflow, name) {
  const jobs = childLines(workflow.split("\n"), (line) => /^\s*jobs:\s*$/.test(line));
  const body = jobs && childLines(jobs, (line) => line.trim() === `${name}:`);
  return body ? dedent(body) : undefined;
}

/** A job's steps, each dedented so its keys (`name:`, `uses:`, `with:`) start at column 0. */
export function steps(jobBody) {
  const lines = jobBody.split("\n");
  const list = childLines(lines, (line) => /^\s*steps:\s*$/.test(line));
  if (!list) return [];
  const itemIndent = Math.min(...list.filter((line) => isContent(line) && line.trimStart().startsWith("- ")).map(indentOf));
  const items = [];
  for (const line of list) {
    if (isContent(line) && indentOf(line) === itemIndent && line.trimStart().startsWith("- ")) {
      items.push([line.replace("- ", "  ")]);
    } else items.at(-1)?.push(line);
  }
  return items.map(dedent);
}

/** The step whose `name:` is `name`, or the first matching a predicate. */
export function findStep(jobSteps, match) {
  const test = typeof match === "string" ? (step) => value(step, "name") === match : match;
  return jobSteps.find(test);
}

/** A block's scalar value for `key` at its shallowest occurrence, without surrounding quotes; undefined when absent. */
export function value(block, key) {
  const lines = block.split("\n").filter((line) => new RegExp(`^\\s*${key.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}:\\s*\\S`).test(line));
  if (!lines.length) return undefined;
  const line = lines.reduce((best, candidate) => (indentOf(candidate) < indentOf(best) ? candidate : best));
  return line.slice(line.indexOf(":") + 1).trim();
}
