export interface Turn {
  degrees: number;
  turns: number;
}

/** Splits an angle into whole turns and the remainder in [0, 360). */
export function wrapAngle(angle: number | string): Turn {
  if (typeof angle === "string") {
    angle = Number(angle);
  }
  if (!Number.isFinite(angle)) {
    throw new RangeError("angle must be finite");
  }
  const degrees: number = ((angle % 360) + 360) % 360;
  return { degrees, turns: Math.floor(angle / 360) };
}
