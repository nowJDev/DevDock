// 수동 새로고침의 진행 단계와 프로젝트별 결과를 표시한다.
import {Check,CircleAlert,Loader2,X} from 'lucide-react';
import type {RefreshStageId,RefreshStageOutcome,RemoteGitState} from '../contracts';
import type {ProjectRefreshReview,RefreshBasisResult,RefreshSourceProblem,RefreshSourceResult} from '../knowledge/contracts';
import '../styles/refresh-status.css';

export interface RefreshBasisDisplayResult extends RefreshBasisResult {
 problems?:RefreshSourceProblem[];
}

export interface RefreshProjectResult {
 projectId:string;
 root:string;
 name:string;
 updated:boolean;
 updatedTasks?:number;
 appliedDocuments?:number;
 syncIssue?:string;
 gitState?:'ok'|'failed'|'unconfigured'|'unavailable';
 gitRemote?:RemoteGitState;
 gitIssue?:string;
 review?:ProjectRefreshReview;
 observationId?:string;
 basisResults?:RefreshBasisDisplayResult[];
 issues:string[];
 referenceIssues?:string[];
 delayed:boolean;
}

export interface RefreshResult {
 projects:RefreshProjectResult[];
 issues:string[];
 preview?:boolean;
 sourceWarnings?:RefreshSourceResult[];
 sourceContinuations?:RefreshSourceResult[];
 retryIssues?:string[];
 reviewFailure?:{projectIds:string[];message:string};
}

export interface RefreshStage {
 id:RefreshStageId;
 status:'waiting'|'running'|RefreshStageOutcome;
 elapsedMs?:number;
 detail?:string;
}

const stageNames:Record<RefreshStageId,string>={
 documents:'공식 원문 확인',progress:'진행률 반영',screen:'프로젝트 화면 갱신',references:'참고 자료 확인',daemon:'데몬 조회',git:'Git 조회',
};
const stageLabels:Record<RefreshStage['status'],string>={
 waiting:'대기',running:'진행 중',completed:'완료',warning:'확인 필요',skipped:'건너뜀',
};

const sourceStates:Record<string,string>={
 partial:'수집 일부 실패',offline:'연결 실패',timeout:'확인 시간 초과',delayed:'확인 지연',denied:'읽기 권한 없음',invalidRoot:'폴더 경로 오류',
};
const problemLabels:Record<string,string>={
 depthLimit:'폴더 깊이 한도 초과',entryLimit:'탐색 항목 한도 초과',fileLimit:'파일 크기 한도 초과',
 scanByteLimit:'소스 전체 읽기 한도 초과',invalidUtf8:'UTF-8 인코딩 오류',changingFile:'읽는 중 파일 변경',
 offline:'연결 실패',timeout:'확인 시간 초과',delayed:'확인 지연',accessDenied:'읽기 권한 없음',
 denied:'읽기 권한 없음',invalidRoot:'폴더 경로 오류',io:'파일 또는 폴더를 읽지 못했습니다.',
 missingFile:'등록된 공식 원문을 찾을 수 없습니다.',invalidPath:'공식 원문 경로를 읽을 수 없습니다.',
 excludedFile:'공식 원문이 수집 범위에서 제외됐습니다.',configConflict:'문서 연결 설정이 변경됐습니다.',
 cacheQuota:'문서 캐시 용량 한도 초과',cacheWait:'문서 캐시 저장 대기',officialRecheck:'공식 원문 다시 확인 필요',
};
const byteFormat=new Intl.NumberFormat('ko-KR');
function fileSize(bytes:number){
 const mib=bytes/(1024*1024);
 return mib>=1?`${mib.toLocaleString('ko-KR',{maximumFractionDigits:2})} MiB (${byteFormat.format(bytes)}바이트)`:`${byteFormat.format(bytes)}바이트`;
}
function ProblemLocation({problem}:{problem:RefreshSourceProblem}){
 const sizes=[problem.actualBytes!==undefined?`실제 ${fileSize(problem.actualBytes)}`:null,
  problem.limitBytes!==undefined?`허용 ${fileSize(problem.limitBytes)}`:null].filter(Boolean);
 return <>{problem.path&&<code>{problem.path}</code>}{sizes.length>0&&<span>{sizes.join(' · ')}</span>}</>;
}
function SourceWarning({source,disabled,onRetry,onSettings}:{
 source:RefreshSourceResult;disabled:boolean;onRetry:(source:RefreshSourceResult)=>void;onSettings:(source:RefreshSourceResult)=>void;
}){
 const name=source.name??source.sourceId;
 const groups=new Map<string,RefreshSourceProblem[]>();
 for(const problem of source.problems??[]){
  const group=groups.get(problem.code)??[];
  group.push(problem);
  groups.set(problem.code,group);
 }
 for(const code of Object.keys(source.problemCounts??{}))if(!groups.has(code))groups.set(code,[]);
 const total=source.problemCount??source.problems?.length??0;
 const omitted=total-(source.problems?.length??0);
 const related=source.projectIds.length;
 const quota=source.cacheQuota;
 return <li><details className="refresh-source-warning">
  <summary className="warning-text">{name} {quota?problemLabels.cacheQuota:sourceStates[source.state]??'수집 확인 필요'}{related?` · 관련 프로젝트 ${related}개`:''}</summary>
  {source.reason&&<p>{source.reason}</p>}
  {source.continuationPending&&<p>다음 확인에서 남은 참고 자료를 이어서 확인합니다.</p>}
  {quota&&<p>사용 {fileSize(quota.usedBytes)} · 추가 필요 {fileSize(quota.requiredAdditionalBytes)} · 한도 {fileSize(quota.limitBytes)} · 회수 {fileSize(quota.reclaimedBytes)}</p>}
  <div className="refresh-row-actions">
   <button type="button" className="subtle-button" disabled={disabled} onClick={()=>onRetry(source)} aria-label={name+' 소스 다시 확인'}>다시 확인</button>
   <button type="button" className="subtle-button" onClick={()=>onSettings(source)} aria-label={name+' 소스 설정'}>소스 설정</button>
  </div>
  {groups.size>0&&<ul className="refresh-source-problems">{[...groups].map(([code,problems])=>{
   const count=source.problemCounts?.[code]??problems.length;
   const examples=problems.filter(problem=>problem.path||problem.actualBytes!==undefined||problem.limitBytes!==undefined);
   const preview=examples.slice(0,3);
   const remaining=examples.slice(preview.length);
   return <li key={code}>
    <strong>{problemLabels[code]??'확인 필요'}{count>0?` · ${count}건`:''}</strong>
    {preview.length>0&&<ul>{preview.map((problem,index)=><li key={index}><ProblemLocation problem={problem}/></li>)}</ul>}
    {remaining.length>0&&<details>
     <summary>경로 {remaining.length}개 더 보기</summary>
     <ul>{remaining.map((problem,index)=><li key={index}><ProblemLocation problem={problem}/></li>)}</ul>
    </details>}
   </li>;
  })}</ul>}
  {omitted>0&&<p>상세 표시 외 {omitted}건</p>}
 </details></li>;
}

function BasisWarning({basis,disabled,onRetry,onReview}:{basis:RefreshBasisDisplayResult;disabled:boolean;onRetry:()=>void;onReview:()=>void}){
 const name=basis.name??basis.basisId;
 const failed=basis.status==='failed';
 return <div className="refresh-basis-warning">
  <span className="warning-text">{name} · {failed?'공식 원문 확인 실패 · 마지막 반영값':'변경 검토 필요'}</span>
  {basis.reason&&!basis.problems?.length&&<span>{basis.reason}</span>}
  {failed&&!!basis.problems?.length&&<ul className="refresh-source-problems" aria-label="공식 원문 오류">
   {basis.problems.map((problem,index)=><li key={index}>
    {problemLabels[problem.code]??'원문 확인 필요'}{' '}<ProblemLocation problem={problem}/>
   </li>)}
  </ul>}
  {failed&&basis.lastConfirmedAt&&<span>마지막 원문 확인 <time dateTime={basis.lastConfirmedAt}>{new Date(basis.lastConfirmedAt).toLocaleString('ko-KR')}</time></span>}
  {failed&&!!basis.retainedVersions?.length&&<details className="refresh-retained-versions">
   <summary>마지막 반영 원문 {basis.retainedVersions.length}개</summary>
   <ul>{basis.retainedVersions.map(version=><li key={version.versionId}>
    {version.path&&<span>{version.path} · </span>}
    <code title={version.sha256}>{version.sha256.slice(0,12)}</code>
    {' · '}<time dateTime={version.capturedAt}>{new Date(version.capturedAt).toLocaleString('ko-KR')}</time>
   </li>)}</ul>
  </details>}
  {failed&&basis.sourceIds.length>0&&<button type="button" className="subtle-button" disabled={disabled} onClick={onRetry} aria-label={name+' 원문 다시 확인'}>원문 다시 확인</button>}
  {!failed&&<button type="button" className="subtle-button" onClick={onReview} aria-label={name+' 변경 검토'}>변경 검토</button>}
 </div>;
}

export function RefreshActions({result,disabled,onReview,onRetry}:{
 result:RefreshProjectResult;disabled:boolean;onReview:(id:string)=>void;onRetry:(id:string)=>void;
}){
 return <>
  {!!result.review?.documents.length&&<button type="button" className="subtle-button" onClick={()=>onReview(result.projectId)} aria-label={result.name+' 자료 보기'}>자료 보기</button>}
  {(result.issues.length>0||result.referenceIssues?.length||result.syncIssue||result.gitState==='failed')&&<button type="button" className="subtle-button" disabled={disabled} onClick={()=>onRetry(result.projectId)} aria-label={result.name+' 다시 확인'}>다시 확인</button>}
 </>;
}

export default function RefreshStatus({running,stages,result,onDismiss,onReview,onRetry,onRetrySource,onRetryBasis,onRetryReview,onSourceSettings,showActions,disabled}:{
 running:boolean;stages:RefreshStage[];result?:RefreshResult;onDismiss:()=>void;onReview:(id:string,official?:boolean)=>void;onRetry:(id:string)=>void;
 onRetrySource:(source:RefreshSourceResult)=>void;onRetryBasis:(id:string,basis:RefreshBasisResult)=>void;
 onRetryReview:(projectIds:string[])=>void;
 onSourceSettings:(source:RefreshSourceResult)=>void;showActions:boolean;disabled:boolean;
}){
 const rows=result?.projects??[];
 const sourceWarnings=result?.sourceWarnings??[];
 const warnedIds=new Set(sourceWarnings.map(source=>source.sourceId));
 const continuations=result?.sourceContinuations?.filter(source=>!warnedIds.has(source.sourceId))??[];
 const reviewFailure=result?.reviewFailure;
 const issues=[...new Set([...(result?.issues??[]),...(result?.retryIssues??[])])];
 const synced=rows.filter(p=>p.updatedTasks||p.appliedDocuments).length;
 const updated=rows.filter(p=>p.updated&&!p.updatedTasks&&!p.appliedDocuments).length;
 const syncFailed=rows.filter(p=>p.syncIssue).length;
 const review=rows.filter(p=>p.review?.documents.length).length;
 const failed=rows.filter(p=>(p.issues.length||p.referenceIssues?.length)&&!p.delayed).length;
 const delayed=rows.filter(p=>p.delayed).length;
 const basisWarnings=rows.flatMap(p=>p.basisResults??[]);
 const basisFailed=basisWarnings.filter(basis=>basis.status==='failed').length;
 const basisReview=basisWarnings.filter(basis=>basis.status==='review').length;
 const gitFailed=rows.filter(p=>p.gitState==='failed'||p.gitState==='unavailable').length;
 const stepWarnings=stages.filter(stage=>stage.status==='warning');
 const allDelayed=delayed>0&&delayed===rows.length&&!syncFailed&&!gitFailed&&!sourceWarnings.length&&!basisFailed&&!basisReview&&!issues.length&&stepWarnings.every(stage=>stage.id==='references');
 const hasIssues=Boolean(failed||syncFailed||delayed||gitFailed||sourceWarnings.length||basisFailed||basisReview||issues.length||stepWarnings.length||reviewFailure);
 const delaySummary=allDelayed?delayed+'개 프로젝트':'확인 지연 '+delayed+'개';
 const counts=[synced&&'자동 반영 '+synced+'개 프로젝트',updated&&'수치 갱신 '+updated+'개',review&&'참고 자료 '+review+'개 프로젝트',syncFailed&&'자동 반영 실패 '+syncFailed+'개',basisFailed&&'공식 원문 확인 실패 '+basisFailed+'개 기준',basisReview&&'변경 검토 필요 '+basisReview+'개 기준',sourceWarnings.length&&'수집 확인 '+sourceWarnings.length+'개 소스',failed&&'읽기 실패 '+failed+'개',delayed&&delaySummary,gitFailed&&'Git 확인 필요 '+gitFailed+'개'].filter(Boolean);
 const heading=allDelayed?'원본 확인 지연':hasIssues?'일부 확인 필요':continuations.length?'참고 자료 이어서 확인':'확인 완료';
 const StatusIcon=running?Loader2:hasIssues?CircleAlert:Check;
 const processed=stages.filter(stage=>stage.status!=='waiting'&&stage.status!=='running').length;
 const progress=stages.length?`${processed}/${stages.length} 처리`:'';
 const summary=counts.join(' · ')||(rows.length?'진행률 변경 없음':issues.length?'실패 사유를 확인해 주세요':'연결된 프로젝트 없음');
 return <section className="refresh-status" aria-label={running?'새로고침 진행 상태':'새로고침 결과'}>
  <div className="refresh-status-heading">
   <StatusIcon className={running?'spin':undefined} size={17} aria-hidden="true"/>
   <p role="status">{(running?['갱신 중',progress]:[heading,summary,progress]).filter(Boolean).join(' · ')}</p>
   {!running&&<button type="button" className="icon-button" aria-label="새로고침 결과 닫기" onClick={onDismiss}><X size={16}/></button>}
  </div>
  {stages.length>0&&<ul className="refresh-stages" aria-label="갱신 단계">{stages.map(stage=><li key={stage.id} data-status={stage.status}>
   <span>{stageNames[stage.id]}</span><strong>{stageLabels[stage.status]}</strong>
   {stage.detail&&<small>{stage.detail}</small>}
  </li>)}</ul>}
  {result?.preview&&<p className="small">읽기 전용 미리보기 · 저장된 문서 자료를 표시합니다.</p>}
  {issues.map(issue=><p key={issue} className="warning-text">{issue}</p>)}
  {reviewFailure&&<div className="refresh-row-actions">
   <span className="warning-text">{reviewFailure.message}</span>
   <button type="button" className="subtle-button" disabled={disabled} onClick={()=>onRetryReview(reviewFailure.projectIds)}>참고 자료 목록 다시 조회</button>
  </div>}
  {continuations.length>0&&<ul className="refresh-source-warnings" aria-label="이어서 확인할 참고 자료">
   {continuations.map(source=><li key={source.sourceId}><button type="button" className="subtle-button"
    disabled={disabled} onClick={()=>onRetrySource(source)}>{source.name??source.sourceId} 이어서 확인</button></li>)}
  </ul>}
  {sourceWarnings.length>0&&<ul className="refresh-source-warnings" aria-label="문서 수집 상태">{sourceWarnings.map(source=><SourceWarning key={source.sourceId} source={source} disabled={disabled} onRetry={onRetrySource} onSettings={onSourceSettings}/>)}</ul>}
  {rows.length>0&&<ul className="refresh-results">{rows.map(row=><li key={row.projectId}>
   <strong>{row.name}</strong>
   <div className="refresh-result-labels">
    {!!row.updatedTasks&&<span className="good-text">자동 반영 {row.updatedTasks}건</span>}
    {!row.updatedTasks&&!!row.appliedDocuments&&<span className="good-text">문서 {row.appliedDocuments}개 반영</span>}
    {row.updated&&!row.updatedTasks&&!row.appliedDocuments&&<span className="good-text">수치 갱신</span>}
    {!!row.review?.documents.length&&<span>참고 자료 {row.review.documents.length}건</span>}
    {!!(row.issues.length||row.referenceIssues?.length)&&<span className="warning-text">{row.delayed?'확인 지연':'읽기 실패'}</span>}
    {!row.updated&&!row.updatedTasks&&!row.appliedDocuments&&!row.review?.documents.length&&!row.issues.length&&!row.referenceIssues?.length&&!row.syncIssue&&!row.basisResults?.some(b=>b.status==='failed'||b.status==='review')&&<span>진행률 변경 없음</span>}
    {row.syncIssue&&<span className="warning-text">{row.syncIssue}</span>}
    {row.gitState==='ok'&&<span className="good-text">원격 Git 확인{row.gitRemote?.ref&&row.gitRemote.head&&` · ${row.gitRemote.ref} ${row.gitRemote.head.slice(0,7)}`}</span>}
    {row.gitState==='unconfigured'&&<span>Git 추적 브랜치 미설정</span>}
    {row.gitState==='failed'&&<span className="warning-text">원격 Git 확인 실패</span>}
    {row.gitState==='unavailable'&&<span className="warning-text">Git 확인 불가</span>}
    {row.gitIssue&&<span className="warning-text">{row.gitIssue}</span>}
    {row.issues.length>0&&<span className="warning-text">{row.issues.join(' · ')}</span>}
    {!!row.referenceIssues?.length&&<span className="warning-text">{row.referenceIssues.join(' · ')}</span>}
   </div>
   {showActions&&<div className="refresh-row-actions"><RefreshActions result={row} disabled={disabled} onReview={onReview} onRetry={onRetry}/></div>}
   {row.basisResults?.filter(basis=>basis.status==='failed'||basis.status==='review').map(basis=><BasisWarning key={basis.basisId} basis={basis}
    disabled={disabled} onRetry={()=>onRetryBasis(row.projectId,basis)} onReview={()=>onReview(row.projectId,true)}/>)}
  </li>)}</ul>}
 </section>;
}
