scope injections;

const first := sql"x = 1";
const second := sql"y = {value}2";
const broken := sql"z = = 3";
