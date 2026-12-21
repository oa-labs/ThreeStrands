import { describe, expect, it } from "vitest";
import { splitSubjectPrefix } from "./subjectPrefix";

describe("splitSubjectPrefix", () => {
  it("leaves a subject with no reply or forward prefix whole", () => {
    expect(splitSubjectPrefix("Welcome to ThreeStrands")).toEqual({
      prefix: "",
      remainder: "Welcome to ThreeStrands",
    });
    expect(splitSubjectPrefix("")).toEqual({ prefix: "", remainder: "" });
  });

  it("splits a single prefix, preserving its case and spacing", () => {
    expect(splitSubjectPrefix("Re: Hello")).toEqual({ prefix: "Re: ", remainder: "Hello" });
    expect(splitSubjectPrefix("FW: Hello")).toEqual({ prefix: "FW: ", remainder: "Hello" });
    expect(splitSubjectPrefix("fwd:Hello")).toEqual({ prefix: "fwd:", remainder: "Hello" });
  });

  it("splits a repeated mixed-case prefix chain as one prefix", () => {
    expect(splitSubjectPrefix("Re: Fwd: Hello")).toEqual({ prefix: "Re: Fwd: ", remainder: "Hello" });
    expect(splitSubjectPrefix("RE: re: FW: Hello")).toEqual({ prefix: "RE: re: FW: ", remainder: "Hello" });
    expect(splitSubjectPrefix("Re:Fwd:Hello")).toEqual({ prefix: "Re:Fwd:", remainder: "Hello" });
  });

  it("treats a subject that is only a prefix chain as all prefix", () => {
    expect(splitSubjectPrefix("Re:")).toEqual({ prefix: "Re:", remainder: "" });
    expect(splitSubjectPrefix("Re: Fwd: ")).toEqual({ prefix: "Re: Fwd: ", remainder: "" });
  });

  it("does not split words that merely start with a prefix", () => {
    expect(splitSubjectPrefix("Regarding: Hello")).toEqual({ prefix: "", remainder: "Regarding: Hello" });
    expect(splitSubjectPrefix("Forward: Hello")).toEqual({ prefix: "", remainder: "Forward: Hello" });
    expect(splitSubjectPrefix("Re : Hello")).toEqual({ prefix: "", remainder: "Re : Hello" });
  });

  it("does not split a prefix that appears later in the subject", () => {
    expect(splitSubjectPrefix("Note: Re: Hello")).toEqual({ prefix: "", remainder: "Note: Re: Hello" });
  });
});
