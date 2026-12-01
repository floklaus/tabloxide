import { open } from '@tauri-apps/plugin-dialog'
import { useState, type FormEvent } from 'react'
import { commands, type Engine, type ValidationIssue } from '../bindings'
import { toMessage } from '../lib/errors'
import {
  runConnectionTest,
  useConnectionStore,
  type TestState,
} from './connectionStore'
import { Field } from './Field'
import {
  MONGODB,
  MYSQL,
  hasParams,
  isDatabaseOptional,
  hasToken,
  isFileEngine,
  issueFor,
  toDraft,
  toProfile,
  withEngine,
  type ConnectionDraft,
  type ConnectionProfile,
} from './formModel'
import { ConnectorDownloadDialog } from '../engines/ConnectorDownloadDialog'
import { findEngine, useEngineStore } from '../engines/engineStore'
import { InstallFromFile } from '../engines/InstallFromFile'
import { EngineSelect, INSTALL_FROM_FILE } from './EngineSelect'
import { ENVIRONMENT_OPTIONS, TLS_OPTIONS, secretOptions } from './options'
import { TagInput } from './TagInput'
import { TestResult } from './TestResult'
import { allTags } from './connectionModel'
import { useWorkspaceStore } from '../workspace/workspaceStore'

type ConnectionFormProps = {
  profile: ConnectionProfile
  isNew: boolean
  /** The user selected "Cancel", or the form stored the connection. */
  onClose: () => void
  /** With this function, a stored connection goes here and `onClose` does not run. */
  onSaved?: (profile: ConnectionProfile) => void
}

/**
 * The form of one database connection. It is a part of the dialog "Database
 * connections", not a dialog of its own.
 */
export function ConnectionForm({
  profile,
  isNew,
  onClose,
  onSaved,
}: ConnectionFormProps) {
  const save = useConnectionStore((state) => state.save)
  const [draft, setDraft] = useState<ConnectionDraft>(() => toDraft(profile))
  const [password, setPassword] = useState('')
  const [issues, setIssues] = useState<ValidationIssue[]>([])
  const [saveError, setSaveError] = useState<string | null>(null)
  const [testState, setTestState] = useState<TestState>()
  const [isBusy, setIsBusy] = useState(false)
  /** The engine whose connector the user must download first. */
  const [download, setDownload] = useState<Engine | null>(null)
  const [isInstallingFile, setIsInstallingFile] = useState(false)
  useEngineStore((state) => state.engines)
  const connections = useWorkspaceStore((state) => state.workspace?.connections)
  const tagSuggestions = allTags(connections ?? [])

  const selectEngine = (engine: Engine) => {
    if (engine === INSTALL_FROM_FILE) {
      setIsInstallingFile(true)
      return
    }
    if (findEngine(engine)?.source.type === 'available') {
      setDownload(engine)
      return
    }
    setDraft((current) => withEngine(current, engine))
  }

  const update = <K extends keyof ConnectionDraft>(
    key: K,
    value: ConnectionDraft[K],
  ) => setDraft((current) => ({ ...current, [key]: value }))

  const text = (
    key: Exclude<keyof ConnectionDraft, 'readOnly' | 'isSrv' | 'tags'>,
  ) => ({
    value: draft[key],
    onChange: (event: { target: { value: string } }) =>
      update(key, event.target.value as never),
  })

  /** Converts the form to a profile. Shows the problems if the form is not valid. */
  const readProfile = (): ConnectionProfile | null => {
    const result = toProfile(draft)
    setIssues(result.ok ? [] : result.issues)
    setSaveError(null)
    return result.ok ? result.profile : null
  }

  const passwordOrNull =
    draft.secretKind === 'keychain' && password !== '' ? password : null

  const handleSubmit = async (event: FormEvent) => {
    event.preventDefault()
    const next = readProfile()
    if (!next) return
    setIsBusy(true)
    const error = await save(next, passwordOrNull)
    setIsBusy(false)
    if (!error) {
      if (onSaved) onSaved(next)
      else onClose()
      return
    }
    setIssues(error.issues)
    setSaveError(error.issues.length > 0 ? null : error.message)
  }

  const handleTest = async () => {
    const next = readProfile()
    if (!next) return
    setTestState({ status: 'testing' })
    setTestState(await runConnectionTest(next, passwordOrNull))
  }

  const error = (field: string) => issueFor(issues, field)
  const isFile = isFileEngine(draft.engine)
  const isMongo = draft.engine === MONGODB
  // InfluxDB 3 has a token and no user.
  const usesToken = hasToken(draft.engine)
  const secretWord = usesToken ? 'token' : 'password'
  const secretLabel = usesToken ? 'Token' : 'Password'
  const hasSocket =
    findEngine(draft.engine)?.info.capabilities.unixSocket ??
    draft.engine === 'postgres'
  // PostgreSQL names the folder of the socket, MySQL names the socket file.
  const isMysql = draft.engine === MYSQL

  /** Lets the user select a database file. A file in the workspace gets a relative path. */
  const chooseFile = async () => {
    try {
      const selected = await open({ directory: false, multiple: false })
      if (typeof selected !== 'string') return
      const relative = await commands.fileRelativePath(selected)
      // A file outside the workspace folder keeps its absolute path.
      update('database', relative.status === 'ok' ? relative.data : selected)
    } catch (failure) {
      setSaveError(toMessage(failure))
    }
  }

  const queryTimeoutField = (
    <Field
      label="Query timeout (seconds)"
      error={error('query_timeout_secs')}
      hint="Empty means no limit."
    >
      {(props) => (
        <input
          {...props}
          type="text"
          inputMode="numeric"
          {...text('queryTimeoutSecs')}
        />
      )}
    </Field>
  )

  return (
    <>
      <form
        className="form"
        aria-label={isNew ? 'New connection' : `Connection ${profile.name}`}
        onSubmit={(event) => void handleSubmit(event)}
        noValidate
      >
        <div className="form__grid">
          <Field label="Database engine">
            {(props) => (
              <EngineSelect
                {...props}
                value={draft.engine}
                onSelect={selectEngine}
              />
            )}
          </Field>
          <Field label="Name" error={error('name')}>
            {(props) => <input {...props} type="text" {...text('name')} />}
          </Field>
          <Field label="Environment">
            {(props) => (
              <select {...props} {...text('environment')}>
                {ENVIRONMENT_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field
            label="Tags"
            error={error('tags')}
            hint="Enter or a comma adds a tag."
          >
            {(props) => (
              <TagInput
                {...props}
                tags={draft.tags}
                suggestions={tagSuggestions}
                onChange={(tags) => update('tags', tags)}
              />
            )}
          </Field>
          {!isFile && (
            <>
              <Field label="Host" error={error('host')}>
                {(props) => <input {...props} type="text" {...text('host')} />}
              </Field>
              <Field label="Port" error={error('port')}>
                {(props) => (
                  <input
                    {...props}
                    type="text"
                    inputMode="numeric"
                    {...text('port')}
                  />
                )}
              </Field>
              <Field
                label={
                  isDatabaseOptional(draft.engine)
                    ? 'Database (optional)'
                    : 'Database'
                }
                error={error('database')}
              >
                {(props) => (
                  <input {...props} type="text" {...text('database')} />
                )}
              </Field>
              {!usesToken && (
                <Field
                  label={isMongo ? 'User (optional)' : 'User'}
                  error={error('user')}
                >
                  {(props) => (
                    <input
                      {...props}
                      type="text"
                      autoComplete="off"
                      {...text('user')}
                    />
                  )}
                </Field>
              )}
            </>
          )}
        </div>

        {isFile && (
          <>
            <Field
              label="Database file"
              error={error('database')}
              hint="A path in the workspace folder, an absolute path, or :memory: for a database in memory. If the file does not exist, the first connection makes it."
            >
              {(props) => (
                <input {...props} type="text" {...text('database')} />
              )}
            </Field>
            <button
              type="button"
              className="button button--small"
              onClick={() => void chooseFile()}
            >
              Select file…
            </button>
          </>
        )}

        {!isFile && (
          <Field label="TLS mode">
            {(props) => (
              <select {...props} {...text('tlsMode')}>
                {TLS_OPTIONS.map((option) => (
                  <option key={option.value} value={option.value}>
                    {option.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}

        {isMongo && (
          <>
            <Field
              label="Auth source"
              hint="The database that has the user. Empty means the database of the connection."
            >
              {(props) => (
                <input {...props} type="text" {...text('authSource')} />
              )}
            </Field>
            <label className="field field--check">
              <input
                type="checkbox"
                checked={draft.isSrv}
                onChange={(event) => update('isSrv', event.target.checked)}
              />
              <span>
                SRV record (MongoDB Atlas). The host is a DNS name that lists
                the servers. The port is not used.
              </span>
            </label>
          </>
        )}

        <label className="field field--check">
          <input
            type="checkbox"
            checked={draft.readOnly}
            onChange={(event) => update('readOnly', event.target.checked)}
          />
          <span>
            Read-only. The database refuses statements that change data or the
            schema.
          </span>
        </label>

        {isFile && queryTimeoutField}
        {!isFile && (
          <>
            <div className="form__grid">
              <Field label={`${secretLabel} source`} error={error('secret')}>
                {(props) => (
                  <select {...props} {...text('secretKind')}>
                    {secretOptions(secretWord).map((option) => (
                      <option key={option.value} value={option.value}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
              {draft.secretKind === 'keychain' && (
                <Field
                  label={secretLabel}
                  hint={
                    isNew
                      ? undefined
                      : `Leave this field empty to keep the stored ${secretWord}.`
                  }
                >
                  {(props) => (
                    <input
                      {...props}
                      type="password"
                      autoComplete="off"
                      value={password}
                      onChange={(event) => setPassword(event.target.value)}
                    />
                  )}
                </Field>
              )}
              {draft.secretKind === 'env-var' && (
                <Field label="Environment variable name">
                  {(props) => (
                    <input {...props} type="text" {...text('envVarName')} />
                  )}
                </Field>
              )}
            </div>

            <details className="form__advanced">
              <summary>Advanced settings</summary>
              <div className="form__grid">
                {hasSocket && (
                  <Field
                    label={isMysql ? 'Socket file' : 'Socket directory'}
                    error={error('socket_path')}
                    hint={
                      isMysql
                        ? 'The Unix socket file of the server, for example /run/mysqld/mysqld.sock. When it has a value, the host is ignored.'
                        : 'Unix socket directory. When it has a value, the host is ignored.'
                    }
                  >
                    {(props) => (
                      <input {...props} type="text" {...text('socketPath')} />
                    )}
                  </Field>
                )}
                <Field
                  label="Connection timeout (seconds)"
                  error={error('connect_timeout_secs')}
                >
                  {(props) => (
                    <input
                      {...props}
                      type="text"
                      inputMode="numeric"
                      {...text('connectTimeoutSecs')}
                    />
                  )}
                </Field>
                {queryTimeoutField}
              </div>
              {hasParams(draft.engine) && (
                <Field
                  label="Extra parameters"
                  error={error('params')}
                  hint="One parameter on each line as name=value."
                >
                  {(props) => (
                    <textarea {...props} rows={3} {...text('params')} />
                  )}
                </Field>
              )}
            </details>
          </>
        )}

        <TestResult state={testState} />
        {saveError && (
          <p className="message message--error" role="alert">
            {saveError}
          </p>
        )}

        <div className="modal__actions">
          <button
            type="button"
            className="button"
            onClick={() => void handleTest()}
            disabled={testState?.status === 'testing'}
          >
            Test connection
          </button>
          <span className="modal__spacer" />
          <button type="button" className="button" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="button button--primary"
            disabled={isBusy}
          >
            Save
          </button>
        </div>
      </form>
      {download !== null && (
        <ConnectorDownloadDialog
          engine={download}
          onInstalled={() => {
            setDraft((current) => withEngine(current, download))
            setDownload(null)
          }}
          onClose={() => setDownload(null)}
        />
      )}
      {isInstallingFile && (
        <InstallFromFile
          onInstalled={(engine) => {
            setDraft((current) => withEngine(current, engine))
            setIsInstallingFile(false)
          }}
          onClose={() => setIsInstallingFile(false)}
        />
      )}
    </>
  )
}
