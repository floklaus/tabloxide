import type {
  QueryLanguage_Serialize as QueryLanguage,
  Risk,
} from '../bindings'

const SQL_LABELS: Record<Risk, string> = {
  drop: 'DROP removes an object',
  truncate: 'TRUNCATE removes all rows',
  alter: 'ALTER changes the structure',
  'delete-without-where': 'DELETE without WHERE removes all rows',
  'update-without-where': 'UPDATE without WHERE changes all rows',
  'write-file': 'The statement writes files on the disk',
  'load-extension': 'The statement adds program code to the database engine',
  'load-file': 'The statement reads a file or a URL from the database server',
  overwrite: 'The statement replaces or changes the documents of a collection',
  unchecked: 'The application cannot check this statement',
}

/** The words of MongoDB, where they are different from SQL. */
const MONGODB_LABELS: Partial<Record<Risk, string>> = {
  drop: 'The statement drops a collection, an index, or a database',
  alter: 'The statement renames or changes a collection',
  'delete-without-where':
    'The statement deletes all documents of the collection',
  'update-without-where':
    'The statement changes all documents of the collection',
}

/** The words of Cypher, where they are different from SQL. */
const CYPHER_LABELS: Partial<Record<Risk, string>> = {
  drop: 'DROP removes an index, a constraint, a database, a user, or a role',
  alter: 'The command changes a database, a user, a role, or the server',
  'delete-without-where':
    'DELETE without a condition deletes each node or relationship that the pattern matches',
  'update-without-where':
    'SET or REMOVE without a condition changes each node or relationship that the pattern matches',
  overwrite: 'CREATE OR REPLACE removes the object that has this name',
  unchecked:
    'The application does not know what this procedure does, so it cannot check the statement',
}

/** The words of a PL/SQL block or a T-SQL batch with several statements. */
const BLOCK_LABELS: Partial<Record<Risk, string>> = {
  unchecked:
    'The block can change or remove data. The application cannot check each statement in it',
}

const LANGUAGE_LABELS: Partial<
  Record<QueryLanguage, Partial<Record<Risk, string>>>
> = {
  'sql-tsql': BLOCK_LABELS,
  'sql-oracle': BLOCK_LABELS,
  'mongodb-shell': MONGODB_LABELS,
  cypher: CYPHER_LABELS,
}

/** The text of a risk for the user, in the words of the query language. */
export function riskLabel(risk: Risk, language: QueryLanguage): string {
  return LANGUAGE_LABELS[language]?.[risk] ?? SQL_LABELS[risk]
}
