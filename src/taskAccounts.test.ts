import { describe, expect, it } from "vitest";
import { isTaskOwnerAccount, taskOwnerAccounts } from "./taskAccounts";

describe("taskOwnerAccounts", () => {
  it("lists mail accounts then calendar accounts", () => {
    expect(taskOwnerAccounts([{ email: "you@example.com" }], [{ email: "cal@example.com" }]))
      .toEqual(["you@example.com", "cal@example.com"]);
  });

  it("gives a calendar-only user the calendar accounts", () => {
    expect(taskOwnerAccounts([], [{ email: "cal@example.com" }, { email: "work@example.com" }]))
      .toEqual(["cal@example.com", "work@example.com"]);
  });

  it("de-duplicates an address shared by mail and calendar, keeping the mail spelling", () => {
    expect(taskOwnerAccounts(
      [{ email: "You@Example.com" }],
      [{ email: "you@example.com" }, { email: "cal@example.com" }],
    )).toEqual(["You@Example.com", "cal@example.com"]);
  });

  it("de-duplicates repeated addresses within each kind", () => {
    expect(taskOwnerAccounts(
      [{ email: "you@example.com" }, { email: "YOU@example.com" }],
      [{ email: "cal@example.com" }, { email: "Cal@example.com" }],
    )).toEqual(["you@example.com", "cal@example.com"]);
  });

  it("is empty with no accounts", () => {
    expect(taskOwnerAccounts([], [])).toEqual([]);
  });
});

describe("isTaskOwnerAccount", () => {
  it("matches without regard to case", () => {
    expect(isTaskOwnerAccount(["You@Example.com"], "you@example.com")).toBe(true);
    expect(isTaskOwnerAccount(["You@Example.com"], "other@example.com")).toBe(false);
    expect(isTaskOwnerAccount([], "you@example.com")).toBe(false);
  });
});
