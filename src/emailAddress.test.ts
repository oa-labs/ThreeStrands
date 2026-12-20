import { describe, expect, it } from "vitest";
import { formatAddress, formatDisplayName, invalidRecipients, isEmailAddress, isPublicGmailAddress, isValidRecipient, normalizeAddressList, normalizePastedEmailAddresses, participantLine, parseAddress, splitAddressList, splitTypedAddresses } from "./emailAddress";

describe("parseAddress", () => {
  it("splits a display name and email out of a From-style header", () => {
    expect(parseAddress("Jane Doe <jane@example.com>")).toEqual({
      name: "Jane Doe",
      email: "jane@example.com",
    });
  });

  it("strips surrounding double quotes from the display name", () => {
    expect(parseAddress('"Doe, Jane" <jane@example.com>')).toEqual({
      name: "Doe, Jane",
      email: "jane@example.com",
    });
  });

  it("unescapes backslash-escaped quotes and backslashes in a quoted display name", () => {
    expect(parseAddress('"Jane \\"J\\" Doe" <jane@example.com>')).toEqual({
      name: 'Jane "J" Doe',
      email: "jane@example.com",
    });
    expect(parseAddress('"C:\\\\Docs" <jane@example.com>')).toEqual({
      name: "C:\\Docs",
      email: "jane@example.com",
    });
  });

  it("collapses runs of whitespace in the display name", () => {
    expect(parseAddress("Jane   Doe <jane@example.com>")).toEqual({
      name: "Jane Doe",
      email: "jane@example.com",
    });
  });

  it("falls back to the email when there is no display name", () => {
    expect(parseAddress("<jane@example.com>")).toEqual({
      name: "jane@example.com",
      email: "jane@example.com",
    });
    expect(parseAddress("jane@example.com")).toEqual({
      name: "jane@example.com",
      email: "jane@example.com",
    });
  });

  it("leaves a name that merely contains an apostrophe untouched", () => {
    expect(parseAddress("Conan O'Brien <conan@example.com>")).toEqual({
      name: "Conan O'Brien",
      email: "conan@example.com",
    });
  });
});

describe("formatDisplayName", () => {
  it("preserves a person's complete display name", () => {
    expect(formatDisplayName("Jane Doe")).toBe("Jane Doe");
    expect(formatDisplayName("Bates, Dan")).toBe("Bates, Dan");
  });

  it("preserves structurally different organization names", () => {
    expect(formatDisplayName("The Freedom Foundation")).toBe("The Freedom Foundation");
    expect(formatDisplayName("New York Times")).toBe("New York Times");
  });

  it("removes a delegated delivery suffix while preserving the complete name", () => {
    expect(formatDisplayName("'The Dev Shop, LLC' via CS-PMO")).toBe("The Dev Shop, LLC");
  });

  it("does not mistake apostrophes or an ordinary quoted name for delegation", () => {
    expect(formatDisplayName("Conan O'Brien")).toBe("Conan O'Brien");
    expect(formatDisplayName("'The Dev Shop, LLC'")).toBe("'The Dev Shop, LLC'");
  });
});

describe("participantLine", () => {
  const me = "Joel Reed <joel@example.com>";
  const own = ["joel@example.com"];

  it("is empty for no participants", () => {
    expect(participantLine([], own)).toBe("");
  });

  it("keeps a single person's name verbatim, inverted commas included", () => {
    expect(participantLine(["Ada Lovelace <ada@example.com>"], [])).toBe("Ada Lovelace");
    expect(participantLine(["Paskey, Ryan <ryan@example.com>"], [])).toBe("Paskey, Ryan");
    expect(participantLine(['"Paskey, Ryan" <ryan@example.com>'], [])).toBe("Paskey, Ryan");
  });

  it("shows a lone own participant as me, ignoring case", () => {
    expect(participantLine([me], own)).toBe("me");
    expect(participantLine(["JOEL@EXAMPLE.COM"], ["Joel@Example.com"])).toBe("me");
  });

  it("shortens several people to first names in stored order, with me for own", () => {
    expect(participantLine(["Paskey, Ryan <ryan@example.com>", me], own)).toBe("Ryan, me");
    expect(participantLine(["Zoe Quinn <zoe@example.com>", "Aaron Zed <aaron@example.com>"], [])).toBe("Zoe, Aaron");
    expect(participantLine(["Ada Lovelace <ada@example.com>", "Grace Hopper <grace@example.com>"], [])).toBe("Ada, Grace");
  });

  it("does not flip names whose comma is a credential or suffix", () => {
    expect(participantLine(["Daniel O'Connor, CFA® <dan@example.com>", me], own)).toBe("Daniel, me");
    expect(participantLine(["Smith, Jr. <smith@example.com>", "Ada Lovelace <ada@example.com>"], [])).toBe("Smith, Ada");
  });

  it("uses the local part for a bare email among several people", () => {
    expect(participantLine(["bob@example.com", "Ada Lovelace <ada@example.com>"], [])).toBe("bob, Ada");
    expect(participantLine(["<carol@example.com>", me], own)).toBe("carol, me");
  });

  it("lists a person once when older stored data repeats their address", () => {
    expect(participantLine(["Ryan <ryan@example.com>", "Paskey, Ryan <RYAN@example.com>", me], own)).toBe("Ryan, me");
    expect(participantLine(["Joel <joel@example.com>", me], own)).toBe("me");
  });

  it("matches own addresses case-insensitively by parsed email", () => {
    expect(participantLine(["Ada Lovelace <ada@example.com>", "Joel <JOEL@EXAMPLE.COM>"], ["Joel@Example.com"])).toBe("Ada, me");
  });
});

describe("splitAddressList", () => {
  it("does not split on a comma inside a quoted display name", () => {
    expect(splitAddressList('"Moss, Dana R" <daniel@example.com>, beth.gold@example.net')).toEqual([
      '"Moss, Dana R" <daniel@example.com>',
      "beth.gold@example.net",
    ]);
  });

  it("keeps an unquoted comma in a display name with its address", () => {
    expect(splitAddressList("Daniel O'Connor, CFA® <doconnor@wealth.example>, beth.gold@example.net")).toEqual([
      "Daniel O'Connor, CFA® <doconnor@wealth.example>",
      "beth.gold@example.net",
    ]);
    expect(splitAddressList("Jane Roe <jane@example.com>, Smith, Pat, PhD <pat@lab.example>").map(parseAddress)).toEqual([
      { name: "Jane Roe", email: "jane@example.com" },
      { name: "Smith, Pat, PhD", email: "pat@lab.example" },
    ]);
  });

  it("does not attach a stray name to a bare address or invent one at the end", () => {
    expect(splitAddressList("Team, bob@example.com")).toEqual(["Team", "bob@example.com"]);
    expect(splitAddressList("bob@example.com, undisclosed-recipients:;")).toEqual(["bob@example.com", "undisclosed-recipients:;"]);
  });
});

describe("recipient validation", () => {
  it("accepts a plain address and rejects names, partial addresses, and separators", () => {
    expect(isEmailAddress("jane@example.com")).toBe(true);
    expect(isEmailAddress(" jane.doe+cal@mail.example.co.uk ")).toBe(true);
    for (const text of ["", "Jane", "jane@", "@example.com", "jane@example", "jane@example.", "jane doe@example.com", "a@b@example.com", "jane@example.com,", "<jane@example.com>"]) {
      expect(isEmailAddress(text), text).toBe(false);
    }
  });

  it("accepts a named recipient by its address", () => {
    expect(isValidRecipient("Jane Doe <jane@example.com>")).toBe(true);
    expect(isValidRecipient('"Doe, Jane" <jane@example.com>')).toBe(true);
    expect(isValidRecipient("Jane Doe <jane>")).toBe(false);
    expect(isValidRecipient("Jane Doe <jane@example.com> carl@example.com")).toBe(false);
  });

  it("splits typed text into addresses and the text left to fix", () => {
    expect(splitTypedAddresses('omar@example.com; "Doe, Jane" <jane@example.com>, bob carl@example\nlee@example.com')).toEqual({
      addresses: [
        { email: "omar@example.com", name: null },
        { email: "jane@example.com", name: "Doe, Jane" },
        { email: "lee@example.com", name: null },
      ],
      rest: "bob carl@example",
    });
    expect(splitTypedAddresses("Jane Doe")).toEqual({ addresses: [], rest: "Jane Doe" });
    expect(splitTypedAddresses("  ")).toEqual({ addresses: [], rest: "" });
  });

  it("lists only the recipients in an address list that are not addresses", () => {
    expect(invalidRecipients('jane@example.com, "Doe, Jane" <jane@example.com>, bob, carl@example')).toEqual(["bob", "carl@example"]);
    expect(invalidRecipients("")).toEqual([]);
  });
});

describe("formatAddress", () => {
  it("quotes a display name holding a comma or other special, escaping quotes and backslashes", () => {
    expect(formatAddress("Fischgrund, Justin", "justin@example.com")).toBe('"Fischgrund, Justin" <justin@example.com>');
    expect(formatAddress('Say "Hi" \\ there', "hi@example.com")).toBe('"Say \\"Hi\\" \\\\ there" <hi@example.com>');
    expect(formatAddress("J. Smith", "j@example.com")).toBe('"J. Smith" <j@example.com>');
    expect(formatAddress("Kelly Sjol", "kelly@example.com")).toBe("Kelly Sjol <kelly@example.com>");
  });

  it("writes the bare address without a name, or when the name is the address", () => {
    expect(formatAddress(null, "a@example.com")).toBe("a@example.com");
    expect(formatAddress("  ", "a@example.com")).toBe("a@example.com");
    expect(formatAddress("A@Example.com", "a@example.com")).toBe("a@example.com");
  });

  it("round-trips through splitting and parsing", () => {
    const names = ["Fischgrund, Justin", 'Say "Hi"', "Kelly Sjol", "O'Brien; Pat (CFO)"];
    const list = names.map((name, index) => formatAddress(name, `p${index}@example.com`)).join(", ");
    expect(splitAddressList(list).map(parseAddress)).toEqual(names.map((name, index) => ({ name, email: `p${index}@example.com` })));
  });
});

describe("normalizeAddressList", () => {
  it("repairs an unquoted comma in a name, keeping the other recipients and the trailing separator", () => {
    expect(normalizeAddressList("Fischgrund, Justin <justin@example.com>, ForceBuilders <dom@example.com>, pj@example.com, "))
      .toBe('"Fischgrund, Justin" <justin@example.com>, ForceBuilders <dom@example.com>, pj@example.com, ');
  });

  it("leaves well-formed lists, empty values, and text still being typed alone", () => {
    expect(normalizeAddressList('"Doe, Jane" <jane@example.com>, bob@example.com')).toBe('"Doe, Jane" <jane@example.com>, bob@example.com');
    expect(normalizeAddressList("")).toBe("");
    expect(normalizeAddressList("bob@example.com, jan")).toBe("bob@example.com, jan");
  });
});


describe("normalizePastedEmailAddresses", () => {
  it.each([
    ["mailto:toddrbinnig@gmail.com", "toddrbinnig@gmail.com"],
    ["  MAILTO:jane+news@example.com  ", "jane+news@example.com"],
    ["mailto:a@example.com,b@example.com?cc=hidden@example.com&subject=Hello&body=Text", "a@example.com,b@example.com"],
    ["mailto:%22Doe%2C%20Jane%22%20%3Cjane@example.com%3E", '"Doe, Jane" <jane@example.com>'],
    ["mailto:a@example.com%0D%0ABcc:%20spy@example.com", "a@example.com Bcc: spy@example.com"],
    ["mailto:a%zz@example.com", "a%zz@example.com"],
    ["mailto:?to=hidden@example.com", ""],
    ["Jane <jane@example.com>, bob@example.com", "Jane <jane@example.com>, bob@example.com"],
    ["https://example.com", "https://example.com"],
  ])("cleans %s", (input, expected) => {
    expect(normalizePastedEmailAddresses(input)).toBe(expected);
  });
});

describe("isPublicGmailAddress", () => {
  it("matches consumer Gmail and Googlemail domains case-insensitively", () => {
    expect(isPublicGmailAddress("user@gmail.com")).toBe(true);
    expect(isPublicGmailAddress("  User@GMAIL.COM  ")).toBe(true);
    expect(isPublicGmailAddress("user@googlemail.com")).toBe(true);
    expect(isPublicGmailAddress("first.last+tag@GoogleMail.Com")).toBe(true);
  });

  it("rejects Workspace, lookalike, and malformed addresses", () => {
    expect(isPublicGmailAddress("user@openarc.net")).toBe(false);
    expect(isPublicGmailAddress("gmail.com@example.com")).toBe(false);
    expect(isPublicGmailAddress("user@gmail.com.example.com")).toBe(false);
    expect(isPublicGmailAddress("user@sub.gmail.com")).toBe(false);
    expect(isPublicGmailAddress("@gmail.com")).toBe(false);
    expect(isPublicGmailAddress("user@@gmail.com")).toBe(false);
    expect(isPublicGmailAddress("")).toBe(false);
    expect(isPublicGmailAddress(null)).toBe(false);
    expect(isPublicGmailAddress(undefined)).toBe(false);
  });
});
