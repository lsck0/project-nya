scope main;

const Nested := struct(Element: type) {
    inner: *Nested(*Element);
};
