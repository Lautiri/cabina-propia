import type { ReactNode } from "react";

interface Column {
  key: string;
  header: string;
}

interface Props {
  caption: string;
  columns: Column[];
  rows: { key: string | number; cells: ReactNode[] }[];
}

/** Dense table: zebra rows, sticky header inside a scrollable wrapper. */
export default function DataTable({ caption, columns, rows }: Props) {
  return (
    <div className="ui-table-wrap">
      <table className="ui-table" aria-label={caption}>
        <thead>
          <tr>
            {columns.map((c) => (
              <th key={c.key} scope="col">
                {c.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.key}>
              {r.cells.map((cell, i) => (
                <td key={columns[i]?.key ?? i}>{cell}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
