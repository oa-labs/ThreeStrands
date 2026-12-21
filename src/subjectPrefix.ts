// A leading reply/forward prefix chain ("Re:", "Fwd:", "Fw:", repeated and in
// any case) that mail clients prepend to a subject. Only a chain anchored at
// the very start counts: "Regarding: …" and a "Re:" later in the subject are
// ordinary subject text.
const SUBJECT_PREFIX = /^(?:(?:re|fwd|fw):[ \t]*)+/i;

/** Splits a subject into its leading reply/forward prefix chain and the rest. */
export function splitSubjectPrefix(subject: string): { prefix: string; remainder: string } {
  const match = SUBJECT_PREFIX.exec(subject);
  if (!match) return { prefix: "", remainder: subject };
  return { prefix: match[0], remainder: subject.slice(match[0].length) };
}
