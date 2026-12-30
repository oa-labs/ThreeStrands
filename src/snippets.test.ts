import { describe, expect, it } from "vitest";
import { firstNameFromRecipient, renderSnippetBody, snippetBodyPreview } from "./snippets";

describe("renderSnippetBody", () => {
  it("replaces {first_name} with the resolved value", () => {
    expect(renderSnippetBody("Hi {first_name}, thanks!", { firstName: "Jane" })).toBe("Hi Jane, thanks!");
  });

  it("leaves the placeholder untouched when no value is available", () => {
    expect(renderSnippetBody("Hi {first_name}!", {})).toBe("Hi {first_name}!");
  });

  it("leaves an unknown token untouched rather than stripping it", () => {
    expect(renderSnippetBody("Hi {last_name}!", { firstName: "Jane" })).toBe("Hi {last_name}!");
  });

  it("replaces every occurrence of a token", () => {
    expect(renderSnippetBody("{first_name}, hi {first_name}", { firstName: "Jane" })).toBe("Jane, hi Jane");
  });

  describe("with a sender-controlled value", () => {
    const parse = (html: string) => {
      const template = document.createElement("template");
      template.innerHTML = html;
      return template.content;
    };

    it.each(["<a/href=https://x>", "<img/src=x/onerror=alert(1)>", "</b><script>alert(1)</script>"])("keeps %s as text", (name) => {
      const html = renderSnippetBody("<b>Hi {first_name}</b>", { firstName: name });
      expect(html).not.toContain(name);
      const content = parse(html);
      expect(content.querySelectorAll("*")).toHaveLength(1);
      expect(content.querySelector("b")!.textContent).toBe(`Hi ${name}`);
    });

    it("escapes entities and quotes so they read back as typed", () => {
      const html = renderSnippetBody('<p title="{first_name}">{first_name}</p>', { firstName: `A&amp;B "C" 'D'` });
      const p = parse(html).querySelector("p")!;
      expect(p.textContent).toBe(`A&amp;B "C" 'D'`);
      expect(p.getAttribute("title")).toBe(`A&amp;B "C" 'D'`);
      expect(p.attributes).toHaveLength(1);
    });
  });
});

describe("firstNameFromRecipient", () => {
  it("extracts the first name from a display name", () => {
    expect(firstNameFromRecipient("Jane Doe <jane@example.com>")).toBe("Jane");
  });

  it("uses only the first of multiple recipients", () => {
    expect(firstNameFromRecipient("Jane Doe <jane@example.com>, Bob Smith <bob@example.com>")).toBe("Jane");
  });

  it("returns undefined when there is no display name", () => {
    expect(firstNameFromRecipient("jane@example.com")).toBeUndefined();
  });

  it("returns undefined for an empty recipient field", () => {
    expect(firstNameFromRecipient("")).toBeUndefined();
  });
});

describe("snippetBodyPreview", () => {
  it("strips style and script contents and collapses whitespace without running handlers", () => {
    delete (window as { previewProbe?: boolean }).previewProbe;
    const html = '<style>body{display:none}</style><script>window.previewProbe = true</script><img src="x" onerror="window.previewProbe = true"><p>Line one<br>  Line two</p><div>Three</div>';
    expect(snippetBodyPreview(html)).toBe("Line one Line two Three");
    expect((window as { previewProbe?: boolean }).previewProbe).toBeUndefined();
  });
});
