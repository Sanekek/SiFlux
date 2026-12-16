#include "routing.h"
#include <algorithm>
#include <limits>
#include <queue>
#include <vector>

namespace Routing {
namespace {
constexpr double pitch = 12;
constexpr double bend = 26;
constexpr double blocked = 1e9; // Allow a last resort for overlapping components.
constexpr double reuse = 0.68;  // Also the minimum edge rate for the A* heuristic.

struct Axis {
    std::vector<double> lines;
    int lower(double v) const { return std::lower_bound(lines.begin(), lines.end(), v) - lines.begin(); }
    int upper(double v) const { return std::upper_bound(lines.begin(), lines.end(), v) - lines.begin(); }
    int size() const { return int(lines.size()); }
    void finish(double start, double end, int limit) {
        const auto [lo, hi] = std::minmax(start, end);
        const double mid = (lo + hi) / 2;
        lines.insert(lines.end(), {lo, hi, mid, lo - pitch, hi + pitch});
        std::sort(lines.begin(), lines.end());
        lines.erase(std::unique(lines.begin(), lines.end()), lines.end());
        // Bound the search even on a full canvas. Keep the outer bypasses,
        // both terminals and the tracks nearest the span of this connection.
        if (size() > limit) {
            auto distance = [&](double v) {
                if (v == lo || v == hi || v == mid)
                    return -1.;
                return std::max({0., lo - v, v - hi});
            };
            std::stable_sort(lines.begin() + 1, lines.end() - 1,
                             [&](double a, double b) { return distance(a) < distance(b); });
            lines[limit - 1] = lines.back();
            lines.resize(limit);
            std::sort(lines.begin(), lines.end());
        }
    }
};

struct Edge {
    double cost = 0;
    double rate = 1;
    double penalty = 0;
};
struct State {
    double cost = std::numeric_limits<double>::infinity();
    int parent = -1;
    Edge forward;
};

// A horizontal and a vertical arrival at the same point have different
// future bend costs. Each state also owns the edge in its positive direction.
struct Grid {
    Axis x, y;
    std::vector<State> states;
    int index(int i, int j) const { return 2 * (j * x.size() + i); }
    int index(QPointF p) const { return index(x.lower(p.x()), y.lower(p.y())); }
    QPointF point(int node) const { return {x.lines[node / 2 % x.size()], y.lines[node / 2 / x.size()]}; }

    // Visit just the edges that enter the open rectangle. Touching the
    // outside of a clearance margin is allowed. The rectangle can straddle
    // two lines even when no grid point lies inside it.
    template <class Fn> void edges(QRectF box, int axis, Fn apply) {
        const auto &along = axis ? y : x;
        const auto &across = axis ? x : y;
        if (axis)
            box = QRectF(box.y(), box.x(), box.height(), box.width());
        int first = std::max(0, along.upper(box.left()) - 1);
        int last = std::min(along.size() - 1, along.lower(box.right()));
        int limit = across.lower(box.bottom());
        for (int j = across.upper(box.top()); j < limit; ++j)
            for (int i = first; i < last; ++i) {
                int node = axis ? index(j, i) : index(i, j);
                apply(states[node + axis].forward, across.lines[j], along.lines[i], along.lines[i + 1]);
            }
    }

    enum class Wire { Previous, Shared, Independent };
    void wire(const QPolygonF &path, Wire kind) {
        for (int k = 1; k < path.size(); ++k) {
            auto box = QRectF(path[k - 1], path[k]).normalized();
            int axis = box.width() == 0;
            double lane = axis ? box.x() : box.y();
            box.adjust(axis ? -pitch : 0, axis ? 0 : -pitch, axis ? pitch : 0, axis ? 0 : pitch);
            // Opposite branches can end on the same trunk without any
            // parallel overlap. Reserve space past each end for the dot,
            // but discount reuse only on the actual segment.
            auto clearance = box;
            if (kind == Wire::Shared)
                clearance.adjust(axis ? 0 : -pitch, axis ? -pitch : 0, axis ? 0 : pitch, axis ? pitch : 0);
            edges(clearance, axis, [&](Edge &edge, double at, double lo, double hi) {
                // A small discount on existing runs resists route flips
                // while still allowing a much shorter path to win.
                // A shared terminal permits exact coincidence only. Keep
                // clearance costs separate so reuse cannot erase them.
                if (kind != Wire::Independent && at == lane) {
                    if (lo < (axis ? box.bottom() : box.right()) && hi > (axis ? box.top() : box.left()))
                        edge.rate = kind == Wire::Previous
                                        ? std::max(reuse, 1. - 6. / (axis ? box.height() : box.width()))
                                        : reuse;
                } else if (kind != Wire::Previous)
                    edge.penalty += at == lane ? 30 : 4;
            });
            if (kind == Wire::Independent)
                edges(box.adjusted(-1, -1, 1, 1), 1 - axis, [&](Edge &edge, double, double lo, double hi) {
                    if (lo <= lane && lane <= hi)
                        edge.cost += (lo == lane || hi == lane) ? 28 : 56;
                });
        }
    }

    QPolygonF search(QPointF start, QPointF end, QPointF from, QPointF to) {
        const int source = index(start), target = index(end);
        using Visit = std::pair<double, int>;
        std::priority_queue<Visit, std::vector<Visit>, std::greater<Visit>> queue;
        auto offer = [&](int node, int parent, double cost) {
            if (cost >= states[node].cost)
                return;
            states[node].cost = cost;
            states[node].parent = parent;
            queue.emplace(cost + reuse * (point(node) - end).manhattanLength(), node);
        };
        for (int axis : {0, 1})
            if (from.isNull() || axis == (from.x() == 0))
                offer(source + axis, -1, 0);
        double best = std::numeric_limits<double>::infinity();
        int finish = -1;
        while (!queue.empty()) {
            auto [estimate, node] = queue.top();
            queue.pop();
            if (estimate >= best)
                break;
            const auto here = point(node);
            const auto cost = states[node].cost;
            if (estimate > cost + reuse * (here - end).manhattanLength())
                continue;
            const int base = node & ~1;
            if (base == target) {
                double total = cost + (to.isNull() || (node & 1) == (to.x() == 0) ? 0 : bend);
                if (total < best) {
                    best = total;
                    finish = node;
                }
                continue;
            }
            for (int axis : {0, 1}) {
                int step = axis ? 2 * x.size() : 2;
                int pos = axis ? base / step : base / 2 % x.size();
                int count = axis ? y.size() : x.size();
                for (int sign : {-1, 1}) {
                    if (pos + sign < 0 || pos + sign >= count)
                        continue;
                    int next = base + sign * step;
                    const auto &edge = states[std::min(base, next) + axis].forward;
                    const auto delta = point(next) - here;
                    // Don't double back along a terminal stub.
                    if ((base == source && QPointF::dotProduct(delta, from) < 0) ||
                        (next == target && QPointF::dotProduct(delta, to) > 0))
                        continue;
                    double turn = (node & 1) == axis ? 0 : bend;
                    // Prefer centered elbows among otherwise equivalent paths.
                    if (turn)
                        turn += .001 * (here - (start + end) / 2).manhattanLength();
                    offer(next + axis, node,
                          cost + turn + edge.cost + (edge.rate + edge.penalty) * delta.manhattanLength());
                }
            }
        }
        QPolygonF path;
        for (int node = finish; node >= 0; node = states[node].parent)
            path.append(point(node));
        std::reverse(path.begin(), path.end());
        return path;
    }
};
} // namespace

bool intersects(const QPolygonF &path, const QRectF &box) {
    for (int k = 1; k < path.size(); ++k) {
        const auto line = QRectF(path[k - 1], path[k]).normalized();
        if (line.left() < box.right() && line.right() > box.left() && line.top() < box.bottom() &&
            line.bottom() > box.top())
            return true;
    }
    return false;
}

QPolygonF route(Port a, Port b, const QList<QRectF> &obstacles, const QList<QPolygonF> &occupied,
                const QPolygonF &previous, const QList<QPolygonF> &shared, bool preview) {
    // Facing pins closer than two stubs already have a direct exit.
    const auto gap = b.point - a.point;
    if (gap.manhattanLength() < 2 * pitch && a.outward == -b.outward &&
        QPointF::dotProduct(gap, a.outward) == gap.manhattanLength())
        return {a.point, b.point};
    // Keep the drag search near its endpoints. Include tracks a pitch
    // outside the window for clearance, and retry without the window if
    // the local grid cannot find an unobstructed path.
    const bool local = preview && occupied.size() > 32;
    constexpr double margin = 4 * pitch;
    const auto window = QRectF(a.point, b.point).normalized().adjusted(-margin, -margin, margin, margin);
    const auto nearby = window.adjusted(-pitch, -pitch, pitch, pitch);
    Grid grid;
    for (const auto &box : obstacles) {
        grid.x.lines.insert(grid.x.lines.end(), {box.left(), box.right()});
        grid.y.lines.insert(grid.y.lines.end(), {box.top(), box.bottom()});
    }
    auto addLanes = [&](const QPolygonF &wire) {
        for (int k = 1; k < wire.size(); ++k) {
            if (local && !nearby.intersects(QRectF(wire[k - 1], wire[k]).normalized().adjusted(-1, -1, 1, 1)))
                continue;
            bool vertical = wire[k].x() == wire[k - 1].x();
            double v = vertical ? wire[k].x() : wire[k].y();
            auto &lines = vertical ? grid.x.lines : grid.y.lines;
            lines.insert(lines.end(), {v - pitch, v + pitch});
        }
    };
    for (const auto &wire : occupied)
        addLanes(wire);
    auto keep = [&](const QPolygonF &path) {
        for (auto p : path) {
            grid.x.lines.push_back(p.x());
            grid.y.lines.push_back(p.y());
        }
    };
    for (const auto &wire : shared) {
        keep(wire);
        addLanes(wire);
    }
    const auto start = a.point + a.outward * pitch, end = b.point + b.outward * pitch;
    if (local) {
        auto trim = [](Axis &axis, double lo, double hi) {
            auto &lines = axis.lines;
            lines.erase(
                std::remove_if(lines.begin(), lines.end(), [&](double v) { return v < lo || v > hi; }),
                lines.end());
            lines.insert(lines.end(), {lo, hi});
        };
        trim(grid.x, window.left(), window.right());
        trim(grid.y, window.top(), window.bottom());
    }
    grid.x.finish(start.x(), end.x(), local ? 32 : 80);
    grid.y.finish(start.y(), end.y(), local ? 32 : 80);
    grid.states.resize(2 * grid.x.size() * grid.y.size());
    for (const auto &box : obstacles)
        for (int axis : {0, 1})
            grid.edges(box, axis, [](Edge &edge, double, double, double) { edge.cost = blocked; });
    // Stabilize near-equal detours around an intervening obstacle. Never
    // introduce grid lines from an old bend or reward a whole stale path.
    for (int k = 1; k < previous.size(); ++k) {
        const auto run = QRectF(previous[k - 1], previous[k]).normalized();
        const auto span = QRectF(start, end).normalized();
        for (const auto &box : obstacles) {
            if (run.height() == 0 && span.left() < box.left() && span.right() > box.right() &&
                run.left() <= box.left() && run.right() >= box.right() &&
                (run.y() == box.top() || run.y() == box.bottom())) {
                grid.wire({{box.left(), run.y()}, {box.right(), run.y()}}, Grid::Wire::Previous);
                break;
            }
            if (run.width() == 0 && span.top() < box.top() && span.bottom() > box.bottom() &&
                run.top() <= box.top() && run.bottom() >= box.bottom() &&
                (run.x() == box.left() || run.x() == box.right())) {
                grid.wire({{run.x(), box.top()}, {run.x(), box.bottom()}}, Grid::Wire::Previous);
                break;
            }
        }
    }
    for (const auto &wire : shared)
        grid.wire(wire, Grid::Wire::Shared);
    for (const auto &wire : occupied)
        if (!local || intersects(wire, nearby))
            grid.wire(wire, Grid::Wire::Independent);
    auto points = grid.search(start, end, a.outward, b.outward);
    if (local &&
        (points.isEmpty() || std::any_of(obstacles.cbegin(), obstacles.cend(),
                                         [&](const QRectF &box) { return intersects(points, box); })))
        return route(a, b, obstacles, occupied, previous, shared);
    points.prepend(a.point);
    points.append(b.point);
    QPolygonF result;
    for (auto p : points) {
        if (!result.isEmpty() && result.last() == p)
            continue;
        if (result.size() >= 2) {
            const auto u = result[result.size() - 2], v = result.last();
            if ((u.x() == v.x() && v.x() == p.x()) || (u.y() == v.y() && v.y() == p.y()))
                result.removeLast();
        }
        result.append(p);
    }
    return result;
}
} // namespace Routing
