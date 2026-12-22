// Names in the order people expect them: upper and lower case together, and
// numbers read as numbers. One shared collator gives the same order as
// localeCompare with these options without rebuilding locale data every time.
const collator = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

export const compareNatural = (first, second) => collator.compare(first, second);
