"""Heapsort — in-place, O(n log n)."""


def heap_sort(items: list, key=None) -> list:
    if key is None:
        key = lambda x: x  # noqa: E731
    arr = list(items)
    n = len(arr)

    def sift_down(start, end):
        root = start
        while True:
            child = 2 * root + 1
            if child > end:
                break
            if child + 1 <= end and key(arr[child]) < key(arr[child + 1]):
                child += 1
            if key(arr[root]) < key(arr[child]):
                arr[root], arr[child] = arr[child], arr[root]
                root = child
            else:
                break

    for start in range(n // 2 - 1, -1, -1):
        sift_down(start, n - 1)
    for end in range(n - 1, 0, -1):
        arr[0], arr[end] = arr[end], arr[0]
        sift_down(0, end - 1)
    return arr
