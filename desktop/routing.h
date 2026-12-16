#pragma once
#include <QPolygonF>

namespace Routing {
struct Port {
    QPointF point, outward;
};

// Rectangles include clearance. Routes contain the two terminals and only
// the corners between them, in endpoint order.
QPolygonF route(Port a, Port b, const QList<QRectF> &obstacles, const QList<QPolygonF> &occupied,
                const QPolygonF &previous = {}, const QList<QPolygonF> &shared = {}, bool preview = false);
bool intersects(const QPolygonF &path, const QRectF &box);
} // namespace Routing
