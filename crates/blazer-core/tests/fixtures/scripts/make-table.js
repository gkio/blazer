#!/usr/bin/env node
// @blazer.schemaVersion 1
// @blazer.title Make Table
// @blazer.mode silent
// @blazer.icon 🧮
// @blazer.package Text
// @blazer.argument1 { "type": "text", "placeholder": "Columns" }
// @blazer.argument2 { "type": "text", "placeholder": "Rows" }
const [columns, rows] = process.argv.slice(2).map(Number);
const line = (cell) => `| ${Array(columns).fill(cell).join(" | ")} |`;
console.log([line(" "), line("---"), ...Array(rows).fill(line(" "))].join("\n"));
