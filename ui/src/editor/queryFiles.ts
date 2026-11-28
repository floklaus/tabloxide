import type { QueryLanguage_Serialize as QueryLanguage } from '../bindings'

type FileType = { name: string; extension: string }

const SQL_FILE: FileType = { name: 'SQL', extension: 'sql' }

/** The file type of a language that does not use `.sql`. */
const FILE_TYPES: Partial<Record<QueryLanguage, FileType>> = {
  cypher: { name: 'Cypher', extension: 'cypher' },
}

/** The file type for the statements of `language`, for example `.cypher`. */
export function queryFileType(language: QueryLanguage): FileType {
  return FILE_TYPES[language] ?? SQL_FILE
}

/** The filter of the dialog "Save as" for a tab in `language`. */
export function saveFilters(language: QueryLanguage) {
  const { name, extension } = queryFileType(language)
  return [{ name, extensions: [extension] }]
}

/** The filter of the dialog "Open file": the files of each language. */
export const OPEN_FILTERS = [
  {
    name: 'Query files',
    extensions: [
      SQL_FILE.extension,
      ...Object.values(FILE_TYPES).map((type) => type.extension),
    ],
  },
]
