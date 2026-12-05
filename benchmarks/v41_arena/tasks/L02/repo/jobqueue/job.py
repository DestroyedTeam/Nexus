"""Job model and status."""

import enum
import time
import uuid
from dataclasses import dataclass, field


class JobStatus(enum.Enum):
    PENDING = "pending"
    RUNNING = "running"
    SUCCEEDED = "succeeded"
    FAILED = "failed"
    CANCELED = "canceled"


@dataclass
class Job:
    """A unit of background work."""

    name: str
    payload: dict = field(default_factory=dict)
    priority: int = 0
    id: str = field(default_factory=lambda: uuid.uuid4().hex)
    status: JobStatus = JobStatus.PENDING
    created_at: float = field(default_factory=time.time)
    started_at: float | None = None
    finished_at: float | None = None
    result: object = None
    error: str | None = None

    def mark_running(self) -> None:
        self.status = JobStatus.RUNNING
        self.started_at = time.time()

    def mark_succeeded(self, result=None) -> None:
        self.status = JobStatus.SUCCEEDED
        self.finished_at = time.time()
        self.result = result

    def mark_failed(self, error: str) -> None:
        self.status = JobStatus.FAILED
        self.finished_at = time.time()
        self.error = error

    def cancel(self) -> None:
        if self.status in (JobStatus.PENDING,):
            self.status = JobStatus.CANCELED

    @property
    def duration(self) -> float | None:
        if self.started_at is None or self.finished_at is None:
            return None
        return self.finished_at - self.started_at
