import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { LocationField } from "./LocationField";
import { contactProfile } from "./test/contactProfile";

function Harness({ initial = "", onSubmit = vi.fn(), onEscape = vi.fn(), guests, ownAddress }: { initial?: string; onSubmit?: () => void; onEscape?: () => void; guests?: string[]; ownAddress?: string }) {
  const [value, setValue] = useState(initial);
  return (
    <form onSubmit={(event) => { event.preventDefault(); onSubmit(); }} onKeyDown={(event) => { if (event.key === "Escape") onEscape(); }}>
      <LocationField value={value} onChange={setValue} guests={guests} ownAddress={ownAddress} />
      <output aria-label="Saved location">{value}</output>
    </form>
  );
}

const places = ["Alloy 26, 100 S Commons, Pittsburgh, PA", "Alloy 26"];

describe("LocationField", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  const type = async (text: string) => {
    fireEvent.change(screen.getByRole("combobox", { name: "Location" }), { target: { value: text } });
    return screen.findByRole("listbox", { name: "Suggested places" });
  };

  it("offers places from the calendar and chooses one with the keyboard instead of submitting", async () => {
    const search = vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(places);
    const onSubmit = vi.fn();
    render(<Harness onSubmit={onSubmit} />);
    await type("alloy");
    expect(search).toHaveBeenCalledWith("alloy");
    const input = screen.getByRole("combobox", { name: "Location" });
    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("option", { name: places[0] })).toHaveAttribute("aria-selected", "true");

    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(screen.getByRole("option", { name: places[1] })).toHaveAttribute("aria-selected", "true");
    expect(input).toHaveAttribute("aria-activedescendant", screen.getByRole("option", { name: places[1] }).id);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(screen.getByRole("option", { name: places[0] })).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(input, { key: "Enter" });

    expect(input).toHaveValue(places[0]);
    expect(onSubmit).not.toHaveBeenCalled();
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("chooses a place with the pointer", async () => {
    vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(places);
    render(<Harness />);
    await type("alloy");
    fireEvent.mouseDown(screen.getByRole("option", { name: places[1] }));
    expect(screen.getByRole("combobox", { name: "Location" })).toHaveValue("Alloy 26");
  });

  it("closes the suggestions on Escape without closing the dialog, and keeps typed text", async () => {
    vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(places);
    const onEscape = vi.fn();
    render(<Harness onEscape={onEscape} />);
    await type("alloy");
    fireEvent.keyDown(screen.getByRole("combobox", { name: "Location" }), { key: "Escape" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(onEscape).not.toHaveBeenCalled();
    expect(screen.getByRole("combobox", { name: "Location" })).toHaveValue("alloy");
    // With nothing open, Escape belongs to the dialog again.
    fireEvent.keyDown(screen.getByRole("combobox", { name: "Location" }), { key: "Escape" });
    expect(onEscape).toHaveBeenCalledTimes(1);
  });

  it("submits typed text as-is when no suggestion is open", async () => {
    vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue([]);
    const onSubmit = vi.fn();
    render(<Harness onSubmit={onSubmit} />);
    const input = screen.getByRole("combobox", { name: "Location" });
    fireEvent.change(input, { target: { value: "Somewhere new" } });
    await waitFor(() => expect(mailClient.searchEventLocations).toHaveBeenCalled());
    fireEvent.submit(input);
    expect(onSubmit).toHaveBeenCalled();
    expect(screen.getByLabelText("Saved location")).toHaveTextContent("Somewhere new");
  });

  it("does not search for the location the dialog opened with", async () => {
    const search = vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(places);
    render(<Harness initial="Alloy 26" />);
    await new Promise((resolve) => setTimeout(resolve, 400));
    expect(search).not.toHaveBeenCalled();
    expect(screen.getByRole("combobox", { name: "Location" })).toHaveAttribute("aria-expanded", "false");
  });

  it("hides a suggestion that matches the text exactly", async () => {
    vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(places);
    render(<Harness />);
    await type("alloy 26");
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([places[0]]);
  });

  describe("with the event's people", () => {
    const office = "140 Kriess Rd, Butler, PA";
    const people = [
      contactProfile({ id: "priya", displayName: "Priya Natarajan", addresses: ["priya@harborlight.example"], location: office }),
      contactProfile({ id: "theo", displayName: "Theo Park", addresses: ["theo@harborlight.example"], location: "140 Kriess Rd Butler PA" }),
      contactProfile({ id: "me", displayName: "Joel Example", addresses: ["you@example.com"], location: "6480 Steubenville Pike, Pittsburgh, PA" }),
    ];
    const mockPeople = () => vi.spyOn(mailClient, "listContactProfiles").mockImplementation(async (query = "") =>
      people.filter((person) => person.addresses.includes(query)));

    it("offers their contacts' places first, named for whose they are, without repeating a calendar place", async () => {
      mockPeople();
      vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(["140 Kriess Rd, Butler, PA", "Pittsburgh Plastics, 140 Kriess Rd, Butler, PA"]);
      render(<Harness guests={["priya@harborlight.example", "theo@harborlight.example"]} ownAddress="you@example.com" />);
      await type("140");
      await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
      const [fromPeople, fromCalendar] = screen.getAllByRole("option");
      expect(fromPeople).toHaveAccessibleName(office);
      expect(fromPeople).toHaveAccessibleDescription("Priya Natarajan, Theo Park");
      expect(fromPeople).toHaveAttribute("aria-selected", "true");
      expect(fromCalendar).toHaveAccessibleName("Pittsburgh Plastics, 140 Kriess Rd, Butler, PA");
      expect(fromCalendar).not.toHaveAccessibleDescription();
    });

    it("finds a person's place by their name, before the calendar search would start, and chooses it", async () => {
      mockPeople();
      const search = vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue([]);
      render(<Harness guests={["priya@harborlight.example"]} ownAddress="you@example.com" />);
      await type("pr");
      expect(search).not.toHaveBeenCalled();
      const input = screen.getByRole("combobox", { name: "Location" });
      expect(screen.getByRole("option", { name: office })).toHaveAccessibleDescription("Priya Natarajan");
      fireEvent.keyDown(input, { key: "Enter" });
      expect(input).toHaveValue(office);
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    });

    it("offers the owner's own place as You", async () => {
      mockPeople();
      vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue([]);
      render(<Harness guests={[]} ownAddress="you@example.com" />);
      await type("joel");
      expect(screen.getByRole("option", { name: "6480 Steubenville Pike, Pittsburgh, PA" })).toHaveAccessibleDescription("You");
    });

    it("lists everyone's places when an empty field is clicked, highlighting none so Return still saves", async () => {
      mockPeople();
      const search = vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue([]);
      const onSubmit = vi.fn();
      render(<Harness guests={["priya@harborlight.example", "theo@harborlight.example"]} ownAddress="you@example.com" onSubmit={onSubmit} />);
      const input = screen.getByRole("combobox", { name: "Location" });
      fireEvent.click(input);
      await screen.findByRole("listbox", { name: "Suggested places" });
      const options = screen.getAllByRole("option");
      // You lead, as in the guest list.
      expect(options.map((option) => option.textContent)).toEqual(["You6480 Steubenville Pike, Pittsburgh, PA", "Priya Natarajan, Theo Park" + office]);
      expect(options.filter((option) => option.getAttribute("aria-selected") === "true")).toEqual([]);
      expect(input).not.toHaveAttribute("aria-activedescendant");
      fireEvent.keyDown(input, { key: "Enter" });
      fireEvent.submit(input);
      expect(onSubmit).toHaveBeenCalled();
      expect(input).toHaveValue("");
      expect(search).not.toHaveBeenCalled();
    });

    it("highlights the first place when Down Arrow opens the list, or the last on Up Arrow", async () => {
      mockPeople();
      vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue([]);
      render(<Harness guests={["priya@harborlight.example"]} ownAddress="you@example.com" />);
      const input = screen.getByRole("combobox", { name: "Location" });
      fireEvent.keyDown(input, { key: "ArrowDown" });
      expect(await screen.findByRole("option", { name: "6480 Steubenville Pike, Pittsburgh, PA" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(input, { key: "Escape" });
      fireEvent.click(input);
      await screen.findByRole("listbox");
      fireEvent.keyDown(input, { key: "ArrowUp" });
      expect(screen.getByRole("option", { name: office })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(input, { key: "Enter" });
      expect(input).toHaveValue(office);
    });

    it("lists everyone's places once a space is typed, and replaces the space with the one chosen", async () => {
      mockPeople();
      vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue([]);
      render(<Harness guests={["priya@harborlight.example"]} />);
      await type(" ");
      fireEvent.mouseDown(screen.getByRole("option", { name: office }));
      expect(screen.getByRole("combobox", { name: "Location" })).toHaveValue(office);
    });

    it("does not open over a location the event already has when clicked", async () => {
      const lookup = mockPeople();
      render(<Harness initial="Room 4B" guests={["priya@harborlight.example"]} />);
      fireEvent.click(screen.getByRole("combobox", { name: "Location" }));
      await new Promise((resolve) => setTimeout(resolve, 50));
      expect(lookup).not.toHaveBeenCalled();
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    });

    it("looks nobody up without people, as in the contact editor", async () => {
      const lookup = mockPeople();
      vi.spyOn(mailClient, "searchEventLocations").mockResolvedValue(places);
      render(<Harness />);
      const input = screen.getByRole("combobox", { name: "Location" });
      fireEvent.click(input);
      fireEvent.keyDown(input, { key: "ArrowDown" });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      await type("alloy");
      expect(lookup).not.toHaveBeenCalled();
    });
  });
});
