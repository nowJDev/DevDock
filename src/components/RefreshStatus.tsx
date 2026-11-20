// 수동 새로고침의 진행 단계와 프로젝트별 결과를 표시한다.
import {Check,CircleAlert,Loader2,X} from 'lucide-react';
import type {RemoteGitState} from '../contracts';
import type {ProjectRefreshReview} from '../knowledge/contracts';
import '../styles/refresh-status.css';

export interface RefreshProjectResult {
 projectId:string;
 name:string;
 updated:boolean;
 updatedTasks?:number;
 appliedDocuments?:number;
 syncIssue?:string;
 gitState?:'ok'|'failed'|'unconfigured'|'unavailable';
 gitRemote?:RemoteGitState;
 review?:ProjectRefreshReview;
 issues:string[];
 delayed:boolean;
}

export interface RefreshResult {
 projects:RefreshProjectResult[];
 issues:string[];
 preview?:boolean;
}

export function RefreshActions({result,disabled,onReview,onRetry}:{
 result:RefreshProjectResult;disabled:boolean;onReview:(id:string)=>void;onRetry:(id:string)=>void;
}){
 return <>
  {!!result.review?.documents.length&&<button type="button" className="subtle-button" onClick={()=>onReview(result.projectId)} aria-label={result.name+' 자료 보기'}>자료 보기</button>}
  {(result.issues.length>0||result.syncIssue||result.gitState==='failed')&&<button type="button" className="subtle-button" disabled={disabled} onClick={()=>onRetry(result.projectId)} aria-label={result.name+' 다시 확인'}>다시 확인</button>}
 </>;
}

export default function RefreshStatus({phase,result,onDismiss,onReview,onRetry,showActions}:{
 phase:string;result?:RefreshResult;onDismiss:()=>void;onReview:(id:string)=>void;onRetry:(id:string)=>void;showActions:boolean;
}){
 const rows=result?.projects??[];
 const synced=rows.filter(p=>p.updatedTasks||p.appliedDocuments).length;
 const updated=rows.filter(p=>p.updated&&!p.updatedTasks&&!p.appliedDocuments).length;
 const syncFailed=rows.filter(p=>p.syncIssue).length;
 const review=rows.filter(p=>p.review?.documents.length).length;
 const failed=rows.filter(p=>p.issues.length&&!p.delayed).length;
 const delayed=rows.filter(p=>p.delayed).length;
 const gitFailed=rows.filter(p=>p.gitState==='failed'||p.gitState==='unavailable').length;
 const allDelayed=delayed>0&&delayed===rows.length&&!syncFailed&&!gitFailed&&!result?.issues.length;
 const hasIssues=Boolean(failed||syncFailed||delayed||gitFailed||result?.issues.length);
 const delaySummary=allDelayed?delayed+'개 프로젝트':'확인 지연 '+delayed+'개';
 const counts=[synced&&'자동 반영 '+synced+'개 프로젝트',updated&&'수치 갱신 '+updated+'개',review&&'참고 자료 '+review+'개 프로젝트',syncFailed&&'자동 반영 실패 '+syncFailed+'개',failed&&'읽기 실패 '+failed+'개',delayed&&delaySummary,gitFailed&&'Git 확인 필요 '+gitFailed+'개'].filter(Boolean);
 const heading=allDelayed?'원본 확인 지연':hasIssues?'일부 확인 필요':'확인 완료';
 const StatusIcon=phase?Loader2:hasIssues?CircleAlert:Check;
 return <section className="refresh-status" aria-label={phase?'새로고침 진행 상태':'새로고침 결과'}>
  <div className="refresh-status-heading">
   <StatusIcon className={phase?'spin':undefined} size={17} aria-hidden="true"/>
   <p role="status">{phase||heading+' · '+(counts.join(' · ')||(rows.length?'진행률 변경 없음':result?.issues.length?'실패 사유를 확인해 주세요':'연결된 프로젝트 없음'))}</p>
   {!phase&&<button type="button" className="icon-button" aria-label="새로고침 결과 닫기" onClick={onDismiss}><X size={16}/></button>}
  </div>
  {!phase&&result?.preview&&<p className="small">읽기 전용 미리보기 · 저장된 문서 자료를 표시합니다.</p>}
  {!phase&&result?.issues.map(issue=><p key={issue} className="warning-text">{issue}</p>)}
  {!phase&&rows.length>0&&<ul className="refresh-results">{rows.map(row=><li key={row.projectId}>
   <strong>{row.name}</strong>
   <div className="refresh-result-labels">
    {!!row.updatedTasks&&<span className="good-text">자동 반영 {row.updatedTasks}건</span>}
    {!row.updatedTasks&&!!row.appliedDocuments&&<span className="good-text">문서 {row.appliedDocuments}개 반영</span>}
    {row.updated&&!row.updatedTasks&&!row.appliedDocuments&&<span className="good-text">수치 갱신</span>}
    {!!row.review?.documents.length&&<span>참고 자료 {row.review.documents.length}건</span>}
    {!!row.issues.length&&<span className="warning-text">{row.delayed?'확인 지연':'읽기 실패'}</span>}
    {!row.updated&&!row.updatedTasks&&!row.appliedDocuments&&!row.review?.documents.length&&!row.issues.length&&!row.syncIssue&&<span>진행률 변경 없음</span>}
    {row.syncIssue&&<span className="warning-text">{row.syncIssue}</span>}
    {row.gitState==='ok'&&<span className="good-text">원격 Git 확인{row.gitRemote?.ref&&row.gitRemote.head&&` · ${row.gitRemote.ref} ${row.gitRemote.head.slice(0,7)}`}</span>}
    {row.gitState==='unconfigured'&&<span>Git 추적 브랜치 미설정</span>}
    {row.gitState==='failed'&&<span className="warning-text">원격 Git 확인 실패</span>}
    {row.gitState==='unavailable'&&<span className="warning-text">Git 확인 불가</span>}
    {row.issues.length>0&&<span className="warning-text">{row.issues.join(' · ')}</span>}
   </div>
   {showActions&&<div className="refresh-row-actions"><RefreshActions result={row} disabled={false} onReview={onReview} onRetry={onRetry}/></div>}
  </li>)}</ul>}
 </section>;
}
