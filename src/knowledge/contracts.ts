// 프로젝트 문서·진행 기준·근거와 반영 이력의 화면 계약을 정의한다.
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
export const knowledgeReadCommands = new Set(['get_document_config','get_report_profile','list_report_handover_files','get_project_resume_documents','get_document_source_states','list_unlinked_documents','list_project_documents','read_document_version','get_analysis_job','list_analysis_jobs','get_import_preview','list_import_batches','get_project_progress','get_project_history','preview_legacy_archive','project_refresh_changes','preview_refresh_cutover']);
export interface ReportProfile {
  projectId: string; revision: number; workHeading: string; templateMode: 'default' | 'custom';
  customTemplate: string | null; skillPath: string; localSaveDirectory: string | null; defaultNasFolderSourceId: string | null;
}
export interface PublishTarget {role:'dailyLog'|'checklist'|'status'|'index';path:string}
export interface DocumentSource {
  sourceId: string; scope: 'global' | 'project'; projectId?: string | null;
  location: 'local' | 'nas'; root: string; roles: string[]; enabled: boolean;
  include?: string[]; exclude?: string[]; archived?: boolean; publishTargets?: PublishTarget[];
  largeReferencePaths?: string[];
}
export interface DocumentConfigView { revision: number; nasIntervalSec: number; localIntervalSec: 5; sources: DocumentSource[] }
export interface SourceSpan { versionId: string; sha256: string; locator: { lines: { start: number; end: number } } | { jsonPointer: string } }
export type TaskState = 'pending' | 'inProgress' | 'blocked' | 'reportedComplete' | 'cancelled';
export interface VerificationEvidence { subjectRevision: number; success: boolean; kind: 'automated' | 'manual' | 'review'; sourceSpan: SourceSpan; fixture: boolean }
export interface BasisTask { taskId: string; title: string; revision: number; state: TaskState; parentId?: string | null; sourceSpan?: SourceSpan | null; verificationEvidence?: VerificationEvidence[]; legacyVerificationEvidence?:{success?:boolean;reference?:string}[]; verified?: boolean }
export interface ProgressBasis { basisId: string; version: number; versions?:number[]; projectId: string; kind: 'summary' | 'development' | 'feature' | 'acceptance' | 'legacy'; name: string; tasks: BasisTask[]; authoritativeSourceIds: string[]; sourceVersionIds: string[] }
export interface Counts { total: number; verified: number; reportedComplete: number; inProgress: number; blocked: number }
export interface ProjectProgressView { projectId: string; revision: number; mode: 'legacy' | 'managed'; basis: ProgressBasis | null; bases: ProgressBasis[]; counts: Counts; reportRatio: number | null; verifiedRatio: number | null; sourceFreshness: string }
export interface DocumentVersion { versionId: string; documentId: string; sourceId: string; path: string; sha256: string; bytes: number; capturedAt: string; authoredDate?: string | null; kind: string; isBasisSource?: boolean }
export interface ProjectRefreshReview {
  projectId: string;
  mode: 'legacy' | 'managed';
  documents: DocumentVersion[];
}
export interface RefreshSourceProblem {
  code: string;
  path?: string;
  actualBytes?: number;
  limitBytes?: number;
  message?: string;
  official?: boolean;
}
export interface RefreshSourceResult {
  sourceId: string;
  state: string;
  projectIds: string[];
  reason?: string;
  name?: string;
  scope?: DocumentSource['scope'];
  location?: DocumentSource['location'];
  projectId?: string | null;
  problems?: RefreshSourceProblem[];
  problemCount?: number;
  problemCounts?: Record<string,number>;
  cacheQuota?: {usedBytes:number;requiredAdditionalBytes:number;limitBytes:number;reclaimedBytes:number};
  historyError?: string | null;
  continuationPending?: boolean;
}
export interface RefreshDocumentTiming {
  phase?: 'official' | 'references';
  location: DocumentSource['location'];
  lockWaitMs: number;
  officialMs?: number;
  discoveryMs?: number;
  sourceTimings?: {sourceId:string;elapsedMs:number;workerMs?:number;cachePrepareMs?:number;cacheWaitMs?:number;cacheWriteMs?:number}[];
}
export interface RefreshSourcesResult {
  sources: RefreshSourceResult[];
  runId?: string;
  observationId?: string;
  historyError?: string | null;
  documentTimings?: RefreshDocumentTiming[];
}
export interface RefreshBasisResult {
  basisId: string;
  name?: string;
  sourceIds: string[];
  status: 'confirmed' | 'updated' | 'failed' | 'review';
  reason?: string | null;
  lastConfirmedAt?: string | null;
  retainedVersions?: {versionId:string;sha256:string;capturedAt:string;path?:string|null}[];
}
export interface ProgressSyncResult {
  projects: { projectId: string; updatedTasks: number; appliedDocuments: number; error?: string | null; basisResults?: RefreshBasisResult[] }[];
  historyError?: string | null;
}
export type CandidateKind = 'workEntry' | 'historicalSnapshot' | 'currentTaskUpdate' | 'basisDefinition' | 'projectLink';
export interface ImportCandidate { candidateId: string; fingerprint: string; kind: CandidateKind; workDate?: string; authoredDate?: string; effectiveDate?: string; sourceSpans: SourceSpan[]; proposedChanges: Json; applied?:boolean; reviewState: 'pending' | 'accepted' | 'rejected' | 'conflict' }
export interface SourceRefreshPreview {
  token: string; documentPath: string; previousVersionId: string; currentVersionId: string;
  beforeCounts: Counts; afterCounts: Counts; candidateIds: string[];
  rows: {taskId:string; beforeState:TaskState; afterState:TaskState; beforeTitle:string; afterTitle:string; beforeSpan:SourceSpan; afterSpan:SourceSpan; requiresApproval:boolean}[];
}
export interface SourceRefreshApplication { previousVersionId: string; currentVersionId: string; previousSha256: string; currentSha256: string; appliedAt: string }
export interface ImportPreview { jobId: string; projectId: string; basisId?: string; basisVersion?:number|null; expectedProjectRevision: number; inputVersionIds: string[]; candidates: ImportCandidate[]; conflicts: string[]; sourceRefresh?: SourceRefreshPreview; sourceRefreshIssue?: string }
export interface AnalysisJob { jobId: string; projectId: string; kind: 'progressAnalysis' | 'dailyReport' | 'documentPublishDraft'; requestId?:string; state: string; inputVersionIds: string[]; expectedProjectRevision: number; basisId?: string; createdAt: string }
export type HistoryBoundary = 'scopeChanged' | 'scopeUnknown';
export interface HistoryPoint { date: string; basisVersion: number; counts: (Omit<Counts,'inProgress'> & {inProgress?:number|null}) | null; origin: 'observed' | 'reconstructed' | 'correction'; coverage: string; sourceSpans: SourceSpan[]; capturedAt: string; approvedCurrent?:boolean; trackingBasis?:string|null; sourceCapturedAt?:string|null }
export interface DailyHistoryPoint extends HistoryPoint { segmentId: string; boundary?: HistoryBoundary }
export interface ProjectHistory { projectId: string; basisId: string; from: string; through: string; points: HistoryPoint[]; workEntries: Json[]; comparisons?: HistoryPoint[]; dailyPoints?: DailyHistoryPoint[] }
