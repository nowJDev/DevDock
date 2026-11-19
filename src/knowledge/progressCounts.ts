// 진행 기준의 말단 작업과 검증 근거를 화면 미리보기용으로 집계한다.
import type {BasisTask,Counts,ProgressBasis,TaskState} from './contracts';

export const taskStateLabels:Record<TaskState,string>={
 pending:'미착수',inProgress:'진행 중',blocked:'막힘',reportedComplete:'완료 보고',cancelled:'취소',
};

export function basisCounts(basis:ProgressBasis):Counts{
 const parents=new Set(basis.tasks.map(task=>task.parentId));
 const leaves=basis.tasks.filter(task=>task.state!=='cancelled'&&!parents.has(task.taskId));
 const verified=(task:BasisTask)=>task.state==='reportedComplete'&&(task.verified||(task.revision===1&&task.legacyVerificationEvidence?.some(evidence=>evidence.success))||
  task.verificationEvidence?.some(evidence=>evidence.success&&!evidence.fixture&&evidence.subjectRevision===task.revision));
 return {
  total:leaves.length,
  verified:leaves.filter(verified).length,
  reportedComplete:leaves.filter(task=>task.state==='reportedComplete'&&!verified(task)).length,
  inProgress:leaves.filter(task=>task.state==='inProgress').length,
  blocked:leaves.filter(task=>task.state==='blocked').length,
 };
}
