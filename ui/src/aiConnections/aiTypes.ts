import type {
  AiConnection_Serialize,
  AiConnectionView_Serialize,
  ModelFeatures_Serialize,
  ModelInfo_Serialize,
  ModelList_Serialize,
  ModelsResult_Serialize,
} from '../bindings'

// The UI reads these values from the backend. Thus it uses the forms that the
// backend writes, in which each field has a value.
export type AiConnection = AiConnection_Serialize
export type AiConnectionView = AiConnectionView_Serialize
export type ModelFeatures = ModelFeatures_Serialize
export type ModelInfo = ModelInfo_Serialize
export type ModelList = ModelList_Serialize
export type ModelsResult = ModelsResult_Serialize
