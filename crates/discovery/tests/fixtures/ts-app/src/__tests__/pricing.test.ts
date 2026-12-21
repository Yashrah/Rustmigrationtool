import { describe, expect, it } from "vitest";
import { parse } from "../lib";
import { total } from "../pricing";

describe("pricing", () => {
  it("adds tax", () => {
    expect(total(10, 2)).toBe(24);
  });

  describe("parse", () => {
    it("clamps", () => {
      expect(parse("5000")).toBe(1000);
    });
  });
});
