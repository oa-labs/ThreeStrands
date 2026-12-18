import type { Snippet } from "../domain";
import type { MailClient } from "./clientTypes";

/** In-memory snippets for the browser demo. */
export function createDemoSnippets(initialSnippets: Snippet[]): Pick<MailClient,
  "listSnippets" | "createSnippet" | "updateSnippet" | "deleteSnippet"> {
  let snippets = initialSnippets;
  return {
    async listSnippets() {
      return structuredClone(snippets);
    },
    async createSnippet(name, body) {
      const normalizedName = name.trim();
      const normalizedBody = body.trim();
      if (!normalizedName) throw new Error("Snippet name cannot be empty");
      if (!normalizedBody) throw new Error("Snippet body cannot be empty");
      const snippet: Snippet = {
        id: `demo-${crypto.randomUUID()}`,
        name: normalizedName,
        body: normalizedBody,
        createdAt: new Date().toISOString(),
      };
      snippets = [...snippets, snippet];
      return structuredClone(snippet);
    },
    async updateSnippet(id, name, body) {
      const snippet = snippets.find((candidate) => candidate.id === id);
      if (!snippet) throw new Error("Snippet not found");
      const normalizedName = name.trim();
      const normalizedBody = body.trim();
      if (!normalizedName) throw new Error("Snippet name cannot be empty");
      if (!normalizedBody) throw new Error("Snippet body cannot be empty");
      snippet.name = normalizedName;
      snippet.body = normalizedBody;
      return structuredClone(snippet);
    },
    async deleteSnippet(id) {
      snippets = snippets.filter((candidate) => candidate.id !== id);
    },
  };
}
